//! Visibility-scheduled weather, with the feeds module's stale-cache behavior.
use echo_brain::{
    feeds::{
        cache::Feed,
        shared::{self, Policy},
        weather::{self, WeatherData},
    },
    http::{CancelToken, HttpClient, HttpConfig},
};
use echo_platform::uiloop::{post, Event};
use std::{path::Path, sync::mpsc, thread::JoinHandle, time::Duration};

use super::popups::weather::{emoji, Now};

/// One forecast as the bar and its popup show it.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    /// `⛅ -1° · Kyiv`, with ` · offline` after it when the data is old.
    pub chip: String,
    /// The day's range for the accessible name.
    pub detail: String,
    /// `city, condition`.
    pub tooltip: String,
    pub now: Now,
}

pub trait WeatherSource: Send + 'static {
    fn fetch(&mut self, city: &str, units: &str, language: &str) -> echo_brain::feeds::Result<WeatherData>;
}

struct LiveWeather {
    client: HttpClient,
    coordinates: Option<weather::Coordinates>,
    coordinate_cache: std::collections::BTreeMap<String, weather::Coordinates>,
}

impl WeatherSource for LiveWeather {
    fn fetch(&mut self, city: &str, units: &str, language: &str) -> echo_brain::feeds::Result<WeatherData> {
        if self.coordinates.is_none() {
            self.coordinates = Some(match weather::builtin_city(city) {
                Some(coords) => coords,
                None => weather::resolve_coordinates(
                    &self.client,
                    weather::GEOCODING_URL,
                    &mut self.coordinate_cache,
                    city,
                    language,
                )?,
            });
        }
        let Some(coords) = self.coordinates.as_ref() else {
            return Err(echo_brain::http::HttpError::Protocol("weather city unavailable".into()));
        };
        weather::fetch_forecast_with_units(&self.client, weather::FORECAST_URL, coords, "today", language, units)
    }
}

/// What the worker found out.
#[derive(Debug, PartialEq)]
pub struct News {
    pub reading: Option<Reading>,
    /// The forecast could not be read now; it may be tried again after this.
    pub retry_in: Option<Duration>,
}

pub struct WeatherWorker {
    tx: Option<mpsc::Sender<()>>,
    pub rx: mpsc::Receiver<News>,
    /// The shared cache's key of this forecast.
    pub key: String,
    cancel: CancelToken,
    join: Option<JoinHandle<()>>,
}
impl WeatherWorker {
    pub fn start(dir: &Path, city: String, units: String, language: String) -> std::io::Result<Self> {
        let cancel = CancelToken::new();
        let config = HttpConfig {
            connect_timeout: Duration::from_secs(3),
            idle_timeout: Duration::from_secs(5),
            total_timeout: Some(Duration::from_secs(8)),
            ..HttpConfig::default()
        };
        let source = LiveWeather {
            client: HttpClient::with_token(&config, cancel.clone()),
            coordinates: None,
            coordinate_cache: std::collections::BTreeMap::new(),
        };
        Self::start_with(dir, city, units, language, cancel, || post(Event::WorkerReady), source)
    }

    pub fn start_with<S: WeatherSource>(
        dir: &Path,
        city: String,
        units: String,
        language: String,
        cancel: CancelToken,
        wake: fn(),
        mut source: S,
    ) -> std::io::Result<Self> {
        let (tx, requests) = mpsc::channel();
        let (results, rx) = mpsc::channel();
        let feeds = shared::in_dir(dir);
        let key = forecast_key(&city, &units, &language);
        let own = key.clone();
        let token = cancel.clone();
        let join = std::thread::Builder::new().name("echo-bar-weather".into()).spawn(move || {
            while requests.recv().is_ok() {
                // Return cached data immediately; a slow network never delays the bar.
                if let Some((data, age)) = feeds.peek::<WeatherData>(&key) {
                    let reading = Some(format_weather(&data, age >= Feed::Weather.ttl()));
                    let _ = results.send(News { reading, retry_in: None });
                    wake();
                }
                // However old, the last forecast is shown marked "offline".
                let policy = Policy { ttl: Feed::Weather.ttl(), keep: u64::MAX };
                let got = feeds.get(&key, policy, &[], false, &token, |_| source.fetch(&city, &units, &language));
                let later = |secs: Option<u64>| secs.map(|s| Duration::from_secs(s.max(1)));
                let news = match got {
                    Ok(got) => {
                        if let Some(e) = &got.failed {
                            echo_platform::warn!("bar weather: {e}");
                        }
                        News { reading: Some(format_weather(&got.value, got.stale)), retry_in: later(got.retry_in) }
                    }
                    Err(f) => {
                        if f.asked && f.error != echo_brain::http::HttpError::Cancelled {
                            echo_platform::warn!("bar weather: {}", f.error);
                        }
                        News { reading: None, retry_in: later(f.retry_in) }
                    }
                };
                let _ = results.send(news);
                wake();
            }
        })?;
        Ok(Self { tx: Some(tx), rx, key: own, cancel, join: Some(join) })
    }
    pub fn refresh(&self) {
        if let Some(tx) = &self.tx {
            let _ = tx.send(());
        }
    }

    pub fn abandon(mut self) {
        self.cancel.cancel();
        self.tx.take();
        self.join.take();
    }
}

fn format_parts(now: &Now, ui_lang: echo_core::i18n::Language) -> (String, String, String) {
    // As the old chip: a bare degree sign in both units, and never "-0".
    let degrees = |v: f64| format!("{:.0}°", v.round() + 0.0);
    let tooltip = if now.stale {
        echo_core::i18n::tr_for(ui_lang, "Last known weather (offline)").to_owned()
    } else {
        [now.city.as_str(), now.condition.as_str()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(", ")
    };
    let chip = format!(
        "{} {} · {}{}",
        emoji(now.code, now.is_day),
        degrees(now.temp),
        now.city,
        if now.stale { echo_core::i18n::tr_for(ui_lang, " · offline") } else { "" }
    );
    let detail = format!("↓{} ↑{} · {}", degrees(now.temp_min), degrees(now.temp_max), now.condition);
    (chip, detail, tooltip)
}

pub(crate) fn retranslate(now: &mut Now, lang: &str) -> (String, String, String) {
    let ui_lang = if lang == "uk" { echo_core::i18n::Language::Uk } else { echo_core::i18n::Language::En };
    let code_lang = if ui_lang == echo_core::i18n::Language::Uk { "uk" } else { "en" };
    now.condition = echo_brain::feeds::weather::condition(now.code, code_lang).to_string();
    format_parts(now, ui_lang)
}

fn format_weather(data: &WeatherData, stale: bool) -> Reading {
    let now = Now {
        city: data.city.clone(),
        condition: data.condition.clone(),
        temp: data.temp,
        temp_min: data.temp_min,
        temp_max: data.temp_max,
        code: data.weather_code,
        is_day: data.is_day,
        humidity: data.humidity,
        wind: data.wind_speed,
        stale,
        hourly: data.hourly.clone(),
        daily: data.daily.clone(),
        utc_offset_seconds: data.utc_offset_seconds,
    };
    let (chip, detail, tooltip) = format_parts(&now, echo_core::i18n::language());
    Reading { chip, detail, tooltip, now }
}
/// Where one city's forecast is cached, for the bar and the chat alike.
pub(crate) fn forecast_key(city: &str, units: &str, language: &str) -> String {
    format!("weather-v2-{:016x}", echo_platform::icons::cache::hash(&format!("{city}|{units}|{language}")))
}
impl Drop for WeatherWorker {
    fn drop(&mut self) {
        self.cancel.cancel();
        self.tx.take();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc, Mutex,
    };

    struct FakeWeather {
        calls: Arc<AtomicUsize>,
        seen: Arc<Mutex<Vec<(String, String, String)>>>,
        temp: f64,
        /// This many first requests fail.
        lost: usize,
    }

    impl WeatherSource for FakeWeather {
        fn fetch(&mut self, city: &str, units: &str, language: &str) -> echo_brain::feeds::Result<WeatherData> {
            if self.calls.fetch_add(1, Ordering::SeqCst) < self.lost {
                return Err(echo_brain::http::HttpError::Timeout);
            }
            self.seen.lock().unwrap().push((city.into(), units.into(), language.into()));
            Ok(WeatherData {
                sky: Default::default(),
                city: city.into(),
                country: "Ukraine".into(),
                date: "2026-12-26".into(),
                day_label: "Today".into(),
                temp: self.temp,
                temp_min: self.temp - 3.0,
                temp_max: self.temp + 2.0,
                condition: "Clear sky".into(),
                hourly: Vec::new(),
                daily: Vec::new(),
                utc_offset_seconds: 0,
                weather_code: 0,
                icon_id: "sun".into(),
                wind_speed: 5.0,
                humidity: 60,
                is_day: true,
            })
        }
    }

    #[test]
    fn worker_uses_chosen_city_and_units_without_network() {
        let dir = std::env::temp_dir().join(format!("echo-weather-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let calls = Arc::new(AtomicUsize::new(0));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let source = FakeWeather { calls: calls.clone(), seen: seen.clone(), temp: 68.0, lost: 0 };
        let worker = WeatherWorker::start_with(
            &dir,
            "Lviv".into(),
            "fahrenheit".into(),
            "en".into(),
            CancelToken::new(),
            || {},
            source,
        )
        .unwrap();

        worker.refresh();
        let first = worker.rx.recv_timeout(Duration::from_secs(5)).unwrap().reading.unwrap();
        assert_eq!(first.chip, "☀️ 68° · Lviv");
        assert_eq!(first.detail, "↓65° ↑70° · Clear sky");
        assert_eq!((first.now.city.as_str(), first.now.humidity, first.now.stale), ("Lviv", 60, false));
        assert_eq!(seen.lock().unwrap().as_slice(), &[("Lviv".into(), "fahrenheit".into(), "en".into())]);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        // Second refresh within TTL returns cached result without calling the source again.
        worker.refresh();
        let cached_immediate = worker.rx.recv_timeout(Duration::from_secs(5)).unwrap().reading.unwrap();
        let cached_after = worker.rx.recv_timeout(Duration::from_secs(5)).unwrap().reading.unwrap();
        assert_eq!(cached_immediate, first);
        assert_eq!(cached_after, first);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        drop(worker);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_lost_forecast_names_its_next_try_and_the_pause_ends_with_the_outage() {
        let dir = std::env::temp_dir().join(format!("echo-weather-lost-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let calls = Arc::new(AtomicUsize::new(0));
        let source = FakeWeather { calls: calls.clone(), seen: Default::default(), temp: 1.0, lost: 1 };
        let worker = WeatherWorker::start_with(
            &dir,
            "Lviv".into(),
            "celsius".into(),
            "en".into(),
            CancelToken::new(),
            || {},
            source,
        )
        .unwrap();
        let next = || worker.rx.recv_timeout(Duration::from_secs(5)).unwrap();
        worker.refresh();
        assert_eq!(next(), News { reading: None, retry_in: Some(Duration::from_secs(30)) });
        // Too early: nobody is asked.
        worker.refresh();
        assert!(next().retry_in.is_some());
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        shared::in_dir(&dir).network_back();
        worker.refresh();
        let got = next();
        assert!(got.reading.is_some() && got.retry_in.is_none());
        assert_eq!(calls.load(Ordering::SeqCst), 2);
        drop(worker);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_cache_without_sky_is_ignored_and_untouched() {
        let dir = std::env::temp_dir().join(format!("echo-weather-v2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let legacy_key = format!("weather-{:016x}", echo_platform::icons::cache::hash("Kyiv|celsius|en"));
        assert_ne!(forecast_key("Kyiv", "celsius", "en"), legacy_key);

        let legacy_json = serde_json::json!({
            "city": "Kyiv",
            "country": "Ukraine",
            "date": "2026-12-30",
            "day_label": "Today",
            "temp": 2.0,
            "temp_min": 0.0,
            "temp_max": 4.0,
            "condition": "Clear",
            "weather_code": 0,
            "icon_id": "sun",
            "wind_speed": 3.0,
            "humidity": 70,
            "is_day": true
        });
        shared::in_dir(&dir)
            .get(&legacy_key, Policy { ttl: 900, keep: 3600 }, &[], false, &CancelToken::new(), |_| Ok(legacy_json))
            .unwrap();
        let legacy_file = dir.join(format!("feed-{legacy_key}.json"));
        let legacy_before = std::fs::read(&legacy_file).unwrap();

        let calls = Arc::new(AtomicUsize::new(0));
        let source = FakeWeather { calls: calls.clone(), seen: Default::default(), temp: 5.0, lost: 0 };
        let worker = WeatherWorker::start_with(
            &dir,
            "Kyiv".into(),
            "celsius".into(),
            "en".into(),
            CancelToken::new(),
            || {},
            source,
        )
        .unwrap();

        worker.refresh();
        let reading = worker.rx.recv_timeout(Duration::from_secs(5)).unwrap().reading.unwrap();
        assert_eq!(reading.now.temp, 5.0);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(std::fs::read(&legacy_file).unwrap(), legacy_before);

        drop(worker);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn replacing_blocked_weather_worker_returns_at_once() {
        let dir = std::env::temp_dir().join(format!("echo-weather-abandon-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        struct BlockedWeather {
            cancel: CancelToken,
            entered: Arc<mpsc::Sender<()>>,
            gate: Arc<(Mutex<bool>, std::sync::Condvar)>,
        }
        impl WeatherSource for BlockedWeather {
            fn fetch(&mut self, _city: &str, _units: &str, _language: &str) -> echo_brain::feeds::Result<WeatherData> {
                let _ = self.entered.send(());
                let (lock, cvar) = &*self.gate;
                let mut open = lock.lock().unwrap();
                while !*open {
                    open = cvar.wait(open).unwrap();
                }
                assert!(self.cancel.is_cancelled());
                Err(echo_brain::http::HttpError::Cancelled)
            }
        }

        let cancel = CancelToken::new();
        let (entered_tx, entered_rx) = mpsc::channel();
        let gate = Arc::new((Mutex::new(false), std::sync::Condvar::new()));
        let worker = WeatherWorker::start_with(
            &dir,
            "Kyiv".into(),
            "celsius".into(),
            "en".into(),
            cancel.clone(),
            || {},
            BlockedWeather { cancel: cancel.clone(), entered: Arc::new(entered_tx), gate: gate.clone() },
        )
        .unwrap();

        worker.refresh();
        entered_rx.recv_timeout(Duration::from_secs(5)).unwrap();

        let started = std::time::Instant::now();
        worker.abandon();
        assert!(started.elapsed() < Duration::from_millis(200));
        assert!(cancel.is_cancelled());

        {
            let (lock, cvar) = &*gate;
            *lock.lock().unwrap() = true;
            cvar.notify_all();
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn retranslate_updates_condition_and_offline_labels_immediately() {
        use echo_core::i18n::{tr_for, Language};

        let data = WeatherData {
            sky: Default::default(),
            city: "Kyiv".into(),
            country: "Ukraine".into(),
            date: "2026-12-30".into(),
            day_label: "Today".into(),
            temp: 5.0,
            temp_min: 1.0,
            temp_max: 7.0,
            condition: echo_brain::feeds::weather::condition(3, "en").into(),
            hourly: Vec::new(),
            daily: Vec::new(),
            utc_offset_seconds: 0,
            weather_code: 3,
            icon_id: "cloud".into(),
            wind_speed: 4.0,
            humidity: 80,
            is_day: true,
        };
        let mut reading = format_weather(&data, true);
        let (chip, detail, tooltip) = retranslate(&mut reading.now, "uk");
        assert_eq!(reading.now.condition, echo_brain::feeds::weather::condition(3, "uk"));
        assert!(chip.contains("5°") && chip.contains("Kyiv") && chip.ends_with(tr_for(Language::Uk, " · offline")));
        assert_eq!(detail, format!("↓1° ↑7° · {}", echo_brain::feeds::weather::condition(3, "uk")));
        assert_eq!(tooltip, tr_for(Language::Uk, "Last known weather (offline)"));
    }
}
