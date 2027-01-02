use super::{invalid, pick, Result};
use crate::http::HttpClient;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const GEOCODING_URL: &str = "https://geocoding-api.open-meteo.com/v1/search";
pub const FORECAST_URL: &str = "https://api.open-meteo.com/v1/forecast";
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Coordinates {
    pub latitude: f64,
    pub longitude: f64,
    pub name: String,
    #[serde(default)]
    pub country: String,
}
fn aliases(city: &str) -> &[&str] {
    match city {
        "ньюйорк" => &["нью-йорк", "new york"],
        "ньюйорку" => &["нью-йорк", "new york"],
        "нью-йорк" => &["нью-йорк", "new york"],
        "нью-йорку" => &["нью-йорк", "new york"],
        "нью йорк" => &["нью-йорк", "new york"],
        "нью йорку" => &["нью-йорк", "new york"],
        "чорнівці" => &["чернівці", "chernivtsi"],
        "чорнівцях" => &["чернівці", "chernivtsi"],
        "одеса" => &["одеса", "odesa"],
        "одесі" => &["одеса", "odesa"],
        "одесу" => &["одеса", "odesa"],
        "суми" => &["суми", "sumy"],
        "сумах" => &["суми", "sumy"],
        "києві" => &["київ"],
        "києву" => &["київ"],
        "львові" => &["львів"],
        "львову" => &["львів"],
        "харкові" => &["харків"],
        "харконі" => &["харків"],
        "миколаєві" => &["миколаїв"],
        "миколаєву" => &["миколаїв"],
        "вінниці" => &["вінниця"],
        "вінницю" => &["вінниця"],
        "полтаві" => &["полтава"],
        "черкасах" => &["черкаси"],
        "чернігові" => &["чернігів"],
        "житомирі" => &["житомир"],
        "хмельницькому" => &["хмельницький"],
        "рівному" => &["рівне"],
        "тернополі" => &["тернопіль"],
        "луцьку" => &["луцьк"],
        "ужгороді" => &["ужгород"],
        "херсоні" => &["херсон"],
        "запоріжжі" => &["запоріжжя"],
        "кропивницькому" => &["кропивницький"],
        "кіровоград" => &["кропивницький"],
        "кіровограді" => &["кропивницький"],
        "дніпропетровськ" => &["дніпро"],
        "дніпропетровську" => &["дніпро"],
        "івано-франківську" => &["івано-франківськ"],
        "івано франківськ" => &["івано-франківськ"],
        "івано франківську" => &["івано-франківськ"],
        "іванофранківськ" => &["івано-франківськ"],
        "іванофранківську" => &["івано-франківськ"],
        "кривому розі" => &["кривий ріг"],
        "білій церкві" => &["біла церква"],
        "кременчуці" => &["кременчук"],
        "кременчуку" => &["кременчук"],
        "сімферополі" => &["сімферополь"],
        "севастополі" => &["севастополь"],
        _ => &[],
    }
}
pub fn builtin_city(city: &str) -> Option<Coordinates> {
    let key = city.trim().to_lowercase();
    let normalized = normalize_city(&key);
    for name in [key.as_str(), normalized.as_str()]
        .into_iter()
        .flat_map(|key| std::iter::once(key).chain(aliases(key).iter().copied()))
    {
        let found = match name {
            "київ" => Some((50.4501, 30.5234, "Київ", "Україна")),
            "харків" => Some((49.9935, 36.2304, "Харків", "Україна")),
            "одеса" => Some((46.4825, 30.7233, "Одеса", "Україна")),
            "дніпро" => Some((48.4647, 35.0462, "Дніпро", "Україна")),
            "львів" => Some((49.8397, 24.0297, "Львів", "Україна")),
            "запоріжжя" => Some((47.8388, 35.1396, "Запоріжжя", "Україна")),
            "вінниця" => Some((49.2331, 28.4682, "Вінниця", "Україна")),
            "полтава" => Some((49.5883, 34.5514, "Полтава", "Україна")),
            "чернігів" => Some((51.4982, 31.2893, "Чернігів", "Україна")),
            "черкаси" => Some((49.4444, 32.0598, "Черкаси", "Україна")),
            "житомир" => Some((50.2547, 28.6587, "Житомир", "Україна")),
            "суми" => Some((50.9077, 34.7981, "Суми", "Україна")),
            "хмельницький" => Some((49.4230, 26.9871, "Хмельницький", "Україна")),
            "чернівці" => Some((48.2915, 25.9403, "Чернівці", "Україна")),
            "рівне" => Some((50.6199, 26.2516, "Рівне", "Україна")),
            "івано-франківськ" => Some((48.9226, 24.7111, "Івано-Франківськ", "Україна")),
            "кропивницький" => Some((48.5079, 32.2623, "Кропивницький", "Україна")),
            "тернопіль" => Some((49.5535, 25.5948, "Тернопіль", "Україна")),
            "луцьк" => Some((50.7472, 25.3254, "Луцьк", "Україна")),
            "ужгород" => Some((48.6208, 22.2879, "Ужгород", "Україна")),
            "миколаїв" => Some((46.9750, 31.9946, "Миколаїв", "Україна")),
            "херсон" => Some((46.6354, 32.6169, "Херсон", "Україна")),
            "кривий ріг" => Some((47.9105, 33.3918, "Кривий Ріг", "Україна")),
            "біла церква" => Some((49.7968, 30.1158, "Біла Церква", "Україна")),
            "кременчук" => Some((49.0685, 33.4204, "Кременчук", "Україна")),
            "сімферополь" => Some((44.9521, 34.1024, "Сімферополь", "Україна")),
            "севастополь" => Some((44.6166, 33.5254, "Севастополь", "Україна")),
            "нью-йорк" => Some((40.7128, -74.0060, "Нью-Йорк", "США")),
            _ => None,
        };
        if let Some((latitude, longitude, name, country)) = found {
            return Some(Coordinates { latitude, longitude, name: name.into(), country: country.into() });
        }
    }
    None
}
fn normalize_city(city: &str) -> String {
    for (suffix, replacement) in [
        ("цях", "ці"),
        ("зьку", "зьк"),
        ("ові", "ів"),
        ("єві", "їв"),
        ("іві", "ів"),
        ("ській", "ськ"),
        ("аві", "ава"),
        ("еві", "ів"),
        ("сах", "си"),
        ("зах", "зи"),
        ("тах", "ти"),
        ("нах", "ни"),
        ("лах", "ли"),
        ("рах", "ри"),
        ("дах", "ди"),
        ("кам", "ки"),
        ("ках", "ки"),
        ("ях", "я"),
        ("ах", "и"),
        ("ні", "на"),
        ("сі", "са"),
        ("ві", "ва"),
        ("рі", "ро"),
        ("ці", "ця"),
        ("зі", "за"),
    ] {
        if let Some(stem) = city.strip_suffix(suffix).filter(|s| !s.is_empty()) {
            return format!("{stem}{replacement}");
        }
    }
    city.into()
}
pub fn geocode_candidates(city: &str) -> Vec<String> {
    let city = city.trim().to_lowercase();
    if city.is_empty() {
        return vec![];
    }
    let mut out = Vec::new();
    let add = |out: &mut Vec<String>, s: String| {
        let s = s.trim().to_string();
        if !s.is_empty() && !out.contains(&s) {
            out.push(s);
        }
    };
    for a in aliases(&city) {
        add(&mut out, (*a).into());
    }
    let norm = normalize_city(&city);
    let bases = if norm != city { vec![norm, city] } else { vec![city] };
    let compounds = |out: &mut Vec<String>, base: &str| {
        add(out, base.replace(' ', "-"));
        for prefix in ["санкт", "нью", "сан", "лос"] {
            if let Some(rest) =
                base.strip_prefix(prefix).filter(|r| !r.starts_with(['-', ' ']) && r.chars().count() >= 3)
            {
                add(out, format!("{prefix}-{rest}"));
            }
        }
    };
    for base in &bases {
        add(&mut out, base.clone());
        compounds(&mut out, base);
    }
    for base in &bases {
        for ending in ["ові", "еві", "єві", "ою", "ом", "ем", "єм", "ах", "ях", "у", "ю", "і", "ї", "а", "я"]
        {
            if let Some(stem) = base.strip_suffix(ending).filter(|s| s.chars().count() >= 3) {
                add(&mut out, stem.into());
            }
        }
    }
    for c in out.clone() {
        compounds(&mut out, &c);
    }
    out
}
#[derive(Debug, Deserialize)]
pub struct Geocoding {
    #[serde(default)]
    pub results: Vec<Coordinates>,
}
pub fn parse_geocoding(bytes: &[u8]) -> Result<Vec<Coordinates>> {
    Ok(super::parse::<Geocoding>(bytes)?.results)
}
pub fn search_cities(
    client: &HttpClient,
    endpoint: &str,
    city: &str,
    lang: &str,
    count: usize,
) -> Result<Vec<Coordinates>> {
    if city.trim().is_empty() {
        return Err(invalid("city name cannot be empty"));
    }
    let url = format!(
        "{endpoint}?name={}&count={}&language={}&format=json",
        super::encode(city),
        count.clamp(1, 100),
        super::encode(lang)
    );
    Ok(client.get_json::<Geocoding>(&url, &[])?.results)
}
pub fn resolve_coordinates(
    client: &HttpClient,
    endpoint: &str,
    cache: &mut BTreeMap<String, Coordinates>,
    city: &str,
    lang: &str,
) -> Result<Coordinates> {
    let key = city.trim().to_lowercase();
    if key.is_empty() {
        return Err(invalid("city name cannot be empty"));
    }
    if let Some(c) = cache.get(&key) {
        return Ok(c.clone());
    }
    if let Some(c) = builtin_city(city) {
        cache.insert(key, c.clone());
        return Ok(c);
    }
    let mut error = None;
    for name in geocode_candidates(city) {
        match search_cities(client, endpoint, &name, lang, 1) {
            Ok(c) => {
                if let Some(c) = c.first() {
                    cache.insert(key, c.clone());
                    return Ok(c.clone());
                }
            }
            Err(e) => error = Some(e),
        }
    }
    Err(error.unwrap_or_else(|| invalid("city not found")))
}
pub fn condition(code: i32, lang: &str) -> &str {
    let (en, uk) = match code {
        0 => ("Clear sky", "Ясно"),
        1 => ("Mainly clear", "Переважно ясно"),
        2 => ("Partly cloudy", "Часткова хмарність"),
        3 => ("Overcast", "Похмуро"),
        45 | 48 => ("Fog", "Туман"),
        51 | 53 | 55 => ("Drizzle", "Мряка"),
        61 | 63 | 65 => ("Rain", "Дощ"),
        66 | 67 => ("Freezing rain", "Крижаний дощ"),
        71 | 73 | 75 | 77 => ("Snowfall", "Снігопад"),
        80..=82 => ("Rain showers", "Злива"),
        85 | 86 => ("Snow showers", "Снігова злива"),
        95 | 96 | 99 => ("Thunderstorm", "Гроза"),
        _ => ("Variable clouds", "Змінна хмарність"),
    };
    pick(lang, en, uk)
}
/// Stable semantic identifiers for the native icon renderer.
pub fn icon_id(code: i32, is_day: bool) -> &'static str {
    match code {
        0 | 1 => {
            if is_day {
                "sun"
            } else {
                "moon"
            }
        }
        2 => {
            if is_day {
                "cloud-sun"
            } else {
                "cloud-moon"
            }
        }
        3 => "cloud",
        45 | 48 => "cloud-fog",
        51 | 53 | 55 => "cloud-drizzle",
        61 | 63 | 65 | 66 | 67 | 80..=82 => "cloud-rain",
        71 | 73 | 75 | 77 | 85 | 86 => "cloud-snow",
        95 | 96 | 99 => "cloud-lightning",
        _ => "cloud",
    }
}
pub fn target_day(target: &str, times: &[String], lang: &str) -> (usize, String) {
    let norm = target.trim().to_lowercase();
    let label = |i| match i {
        0 => pick(lang, "Today", "Сьогодні").into(),
        1 => pick(lang, "Tomorrow", "Завтра").into(),
        2 => pick(lang, "Day after tomorrow", "Післязавтра").into(),
        _ => times.get(i).cloned().unwrap_or_default(),
    };
    let index = match norm.as_str() {
        "" | "today" | "сьогодні" | "now" | "зараз" | "0" => Some(0),
        "tomorrow" | "завтра" | "1" | "+1" | "+1d" => Some(1),
        "day_after_tomorrow" | "after_tomorrow" | "післязавтра" | "2" | "+2" => Some(2),
        _ => None,
    };
    if let Some(i) = index.or_else(|| times.iter().position(|t| t == &norm)) {
        return (i, label(i));
    }
    let weekday = [
        &["sunday", "неділя", "нд"][..],
        &["monday", "понеділок", "пн"],
        &["tuesday", "вівторок", "вт"],
        &["wednesday", "середа", "ср"],
        &["thursday", "четвер", "чт"],
        &["friday", "п'ятниця", "пятниця", "пт"],
        &["saturday", "субота", "сб"],
    ]
    .iter()
    .position(|names| names.contains(&norm.as_str()));
    if let Some(wd) = weekday {
        for (i, date) in times.iter().enumerate() {
            if date_weekday(date) == Some(wd) {
                return (i, if i < 2 { label(i) } else { target.into() });
            }
        }
    }
    (0, label(0))
}
fn date_weekday(date: &str) -> Option<usize> {
    let parts: Vec<i32> = date.split('-').map(str::parse).collect::<std::result::Result<_, _>>().ok()?;
    if parts.len() != 3 {
        return None;
    }
    let (mut y, m, d) = (parts[0], parts[1], parts[2]);
    if !(1..=9999).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    if m < 3 {
        y -= 1;
    }
    let offsets = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    Some((y + y / 4 - y / 100 + y / 400 + offsets[(m - 1) as usize] + d).rem_euclid(7) as usize)
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct WeatherData {
    #[serde(default)]
    pub sky: echo_core::hub::SkyData,
    pub city: String,
    pub country: String,
    pub date: String,
    pub day_label: String,
    pub temp: f64,
    pub temp_min: f64,
    pub temp_max: f64,
    pub condition: String,
    pub weather_code: i32,
    pub icon_id: String,
    pub wind_speed: f64,
    pub humidity: i32,
    pub is_day: bool,
    #[serde(default)]
    pub hourly: Vec<HourlyWeather>,
    #[serde(default)]
    pub daily: Vec<DailyWeather>,
    #[serde(default)]
    pub utc_offset_seconds: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct DailyWeather {
    pub time: String,
    pub min: f64,
    pub max: f64,
    pub code: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HourlyWeather {
    pub time: String,
    pub temp: f64,
    pub code: i32,
    pub is_day: bool,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Hourly {
    time: Vec<String>,
    temperature_2m: Vec<Option<f64>>,
    weather_code: Vec<Option<i32>>,
    is_day: Vec<Option<i32>>,
}
impl Hourly {
    fn readings(self) -> Vec<HourlyWeather> {
        self.time
            .into_iter()
            .zip(self.temperature_2m)
            .zip(self.weather_code)
            .zip(self.is_day)
            .filter_map(|(((time, temp), code), day)| {
                let temp = temp.filter(|t| t.is_finite())?;
                if time.len() != 16 || time.as_bytes().get(10) != Some(&b'T') {
                    return None;
                }
                Some(HourlyWeather { time, temp, code: code?, is_day: day? == 1 })
            })
            .collect()
    }
}
#[derive(Debug, Deserialize)]
pub struct Forecast {
    #[serde(default)]
    utc_offset_seconds: i32,
    current: Current,
    #[serde(default)]
    hourly: Hourly,
    #[serde(default)]
    daily: Daily,
}
#[derive(Debug, Deserialize)]
struct Current {
    temperature_2m: f64,
    relative_humidity_2m: i32,
    is_day: i32,
    weather_code: i32,
    wind_speed_10m: f64,
}
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Daily {
    sunrise: Vec<String>,
    sunset: Vec<String>,
    time: Vec<String>,
    weather_code: Vec<Option<i32>>,
    temperature_2m_max: Vec<Option<f64>>,
    temperature_2m_min: Vec<Option<f64>>,
    wind_speed_10m_max: Vec<f64>,
    relative_humidity_2m_mean: Vec<i32>,
}
pub fn parse_forecast(bytes: &[u8], coords: &Coordinates, target: &str, lang: &str) -> Result<WeatherData> {
    forecast_data(super::parse(bytes)?, coords, target, lang)
}
pub fn forecast_data(f: Forecast, c: &Coordinates, target: &str, lang: &str) -> Result<WeatherData> {
    let (i, day_label) = target_day(target, &f.daily.time, lang);
    let daily =
        f.daily
            .time
            .iter()
            .zip(&f.daily.temperature_2m_min)
            .zip(&f.daily.temperature_2m_max)
            .zip(&f.daily.weather_code)
            .filter_map(|(((time, min), max), code)| {
                let (min, max, code) = ((*min)?, (*max)?, (*code)?);
                (echo_core::weather::weekday(time).is_some() && min.is_finite() && max.is_finite())
                    .then(|| DailyWeather { time: time.clone(), min, max, code })
            })
            .collect();
    let sky = echo_core::hub::SkyData {
        utc_offset_seconds: Some(f.utc_offset_seconds),
        latitude: Some(c.latitude),
        longitude: Some(c.longitude),
        sunrise: f.daily.sunrise.first().cloned().unwrap_or_default(),
        sunset: f.daily.sunset.first().cloned().unwrap_or_default(),
        code: Some(f.current.weather_code),
        daily: f
            .daily
            .time
            .iter()
            .zip(&f.daily.temperature_2m_min)
            .zip(&f.daily.temperature_2m_max)
            .zip(&f.daily.weather_code)
            .filter_map(|(((date, min), max), code)| {
                Some(echo_core::hub::Day { date: date.clone(), min: (*min)?, max: (*max)?, code: (*code)? })
            })
            .collect(),
    };
    let d = f.daily;
    let (temp, min, max, code, wind, humidity, is_day, date) = if i == 0 || i >= d.time.len() {
        (
            f.current.temperature_2m,
            d.temperature_2m_min.first().copied().flatten().unwrap_or(0.0),
            d.temperature_2m_max.first().copied().flatten().unwrap_or(0.0),
            f.current.weather_code,
            f.current.wind_speed_10m,
            f.current.relative_humidity_2m,
            f.current.is_day == 1,
            d.time.first().cloned().unwrap_or_default(),
        )
    } else {
        let min = d.temperature_2m_min.get(i).copied().flatten().ok_or_else(|| invalid("incomplete daily forecast"))?;
        let max = d.temperature_2m_max.get(i).copied().flatten().ok_or_else(|| invalid("incomplete daily forecast"))?;
        (
            max,
            min,
            max,
            d.weather_code.get(i).copied().flatten().ok_or_else(|| invalid("missing daily code"))?,
            *d.wind_speed_10m_max.get(i).ok_or_else(|| invalid("missing daily wind"))?,
            *d.relative_humidity_2m_mean.get(i).ok_or_else(|| invalid("missing daily humidity"))?,
            true,
            d.time[i].clone(),
        )
    };
    Ok(WeatherData {
        sky,
        hourly: f.hourly.readings(),
        daily,
        utc_offset_seconds: f.utc_offset_seconds,
        city: c.name.clone(),
        country: c.country.clone(),
        date,
        day_label,
        temp,
        temp_min: min,
        temp_max: max,
        condition: condition(code, lang).into(),
        weather_code: code,
        icon_id: icon_id(code, is_day).into(),
        wind_speed: wind,
        humidity,
        is_day,
    })
}
pub fn forecast_url(endpoint: &str, c: &Coordinates, units: &str) -> String {
    let unit_param = if units.eq_ignore_ascii_case("fahrenheit") { "&temperature_unit=fahrenheit" } else { "" };
    format!(
        "{endpoint}?latitude={:.4}&longitude={:.4}&current=temperature_2m,relative_humidity_2m,is_day,weather_code,wind_speed_10m&hourly=temperature_2m,weather_code,is_day&daily=sunrise,sunset,weather_code,temperature_2m_max,temperature_2m_min,wind_speed_10m_max,relative_humidity_2m_mean&timezone=auto{unit_param}",
        c.latitude, c.longitude
    )
}
pub fn fetch_forecast(
    client: &HttpClient,
    endpoint: &str,
    c: &Coordinates,
    target: &str,
    lang: &str,
) -> Result<WeatherData> {
    fetch_forecast_with_units(client, endpoint, c, target, lang, "celsius")
}
pub fn fetch_forecast_with_units(
    client: &HttpClient,
    endpoint: &str,
    c: &Coordinates,
    target: &str,
    lang: &str,
    units: &str,
) -> Result<WeatherData> {
    if !c.latitude.is_finite() || !c.longitude.is_finite() || c.latitude.abs() > 90.0 || c.longitude.abs() > 180.0 {
        return Err(invalid("invalid coordinates"));
    }
    forecast_data(client.get_json(&forecast_url(endpoint, c, units), &[])?, c, target, lang)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hourly_forecast_skips_nulls_and_incomplete_rows() {
        let data: Hourly = serde_json::from_str(
            r#"{
            "time":["2026-12-26T12:00","2026-12-26T13:00","2026-12-26T14:00","bad","2026-12-26T16:00"],
            "temperature_2m":[7.5,null,8.0,9.0,10.0],
            "weather_code":[3,0,null,0,0],"is_day":[1,1,1,1]
        }"#,
        )
        .unwrap();
        assert_eq!(
            data.readings(),
            vec![HourlyWeather { time: "2026-12-26T12:00".into(), temp: 7.5, code: 3, is_day: true }]
        );
        assert!(serde_json::from_str::<Hourly>("{}").unwrap().readings().is_empty());
    }

    #[test]
    fn hourly_is_in_the_same_request_and_old_forecasts_remain_readable() {
        let coords = Coordinates { latitude: 0.0, longitude: 0.0, name: "Fixture".into(), country: String::new() };
        assert!(forecast_url(FORECAST_URL, &coords, "celsius").contains("&hourly=temperature_2m,weather_code,is_day"));
        let old = br#"{"current":{"temperature_2m":7,"relative_humidity_2m":50,"is_day":1,"weather_code":3,"wind_speed_10m":5},"daily":{"time":["2026-12-26"]}}"#;
        let forecast = parse_forecast(old, &coords, "today", "en").unwrap();
        assert!(forecast.hourly.is_empty());
        let mut saved = serde_json::to_value(forecast).unwrap();
        saved.as_object_mut().unwrap().remove("hourly");
        assert!(serde_json::from_value::<WeatherData>(saved).unwrap().hourly.is_empty());
    }

    #[test]
    fn old_cache_remains_readable_and_forecast_arrays_are_optional() {
        let json = r#"{"city":"Test City","country":"Test","date":"2026-12-30","day_label":"Today","temp":-0.1,"temp_min":-2.0,"temp_max":3.0,"condition":"Cloudy","weather_code":3,"icon_id":"cloud","wind_speed":2.0,"humidity":80,"is_day":true}"#;
        let data: WeatherData = serde_json::from_str(json).unwrap();
        assert!(data.hourly.is_empty() && data.daily.is_empty());
        assert_eq!(data.temp, -0.1);
    }

    #[test]
    fn one_response_carries_current_hourly_and_daily_with_city_timezone() {
        let json = br#"{"utc_offset_seconds":7200,"current":{"temperature_2m":2,"relative_humidity_2m":80,"is_day":1,"weather_code":3,"wind_speed_10m":4},"hourly":{"time":["2026-12-30T10:00","2026-12-30T11:00","bad","2026-12-30T13:00"],"temperature_2m":[2,null,4,5],"weather_code":[3,0,0],"is_day":[1,1,1,1]},"daily":{"time":["2026-12-30","2026-12-31","2027-01-01"],"temperature_2m_min":[-2,null,-1],"temperature_2m_max":[3,4,5],"weather_code":[3,0,61]}}"#;
        let coords = Coordinates { latitude: 50.0, longitude: 30.0, name: "Test City".into(), country: "Test".into() };
        let data = parse_forecast(json, &coords, "today", "en").unwrap();
        assert_eq!(data.utc_offset_seconds, 7200);
        assert_eq!(data.hourly.len(), 1);
        assert_eq!(data.hourly[0].temp, 2.0);
        assert_eq!(data.daily.len(), 2);
        assert_eq!(data.daily[0].min, -2.0);
        assert_eq!(data.daily[1].code, 61);
        let url = forecast_url(FORECAST_URL, &coords, "fahrenheit");
        assert!(url.contains("&hourly=temperature_2m,weather_code,is_day&daily="));
        assert!(url.contains("&timezone=auto"));
    }

    #[test]
    fn forecast_url_adds_fahrenheit_only_when_requested() {
        let coords =
            Coordinates { latitude: 49.8397, longitude: 24.0297, name: "Lviv".into(), country: "Ukraine".into() };
        assert!(!forecast_url(FORECAST_URL, &coords, "celsius").contains("temperature_unit"));
        assert!(forecast_url(FORECAST_URL, &coords, "fahrenheit").ends_with("&temperature_unit=fahrenheit"));
    }
}
