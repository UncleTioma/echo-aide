//! Hub snapshots and ticket quotes from the existing shared feed cache.
use super::*;

/// Cached public feeds only; used before the window's first paint.
pub(crate) fn hub_cached(dir: &Path, s: &Settings, id: &str) -> Option<echo_core::widgets::Widget> {
    hub_cached_for(dir, s, id, i18n::language())
}

pub(crate) fn hub_cached_for(
    dir: &Path,
    s: &Settings,
    id: &str,
    ui_lang: i18n::Language,
) -> Option<echo_core::widgets::Widget> {
    use echo_core::widgets::{Load, Widget};
    let feeds = shared::in_dir(dir);
    let lang = if ui_lang == i18n::Language::Uk { "uk" } else { "en" };
    match id {
        "weather" => {
            let (d, _) = feeds.peek::<weather::WeatherData>(&forecast_key(&s.default_city, &s.weather_units, lang))?;
            Some(Widget::Weather {
                city: Some(d.city.clone()),
                state: Load::Ready(Weather {
                    sky: d.sky,
                    hourly: d
                        .hourly
                        .into_iter()
                        .map(|h| echo_core::hub::Hour { time: h.time, temp: h.temp, code: h.code, is_day: h.is_day })
                        .collect(),
                    city: d.city,
                    temp: d.temp,
                    min: d.temp_min,
                    max: d.temp_max,
                    condition: d.condition,
                    wind: d.wind_speed,
                    humidity: d.humidity,
                }),
            })
        }
        "projects" => {
            let launcher = ProjectLauncher::new(Some(dir), &*s.project_roots, &*s.preferred_ide);
            Some(Widget::Projects {
                state: Load::Ready(
                    launcher
                        .cached_projects()
                        .iter()
                        .map(|p| ProjectRow {
                            name: p.name.clone(),
                            path: p.path.clone(),
                            kind: p.project_type.clone(),
                        })
                        .collect(),
                ),
            })
        }
        "news" => {
            let lang = match s.news_language.as_str() {
                "uk" => "uk",
                "en" => "en",
                _ => lang,
            };
            let topic = "it";
            let (articles, age) = feeds.peek::<Vec<news::Article>>(&format!("news-{lang}-{topic}"))?;
            Some(Widget::News {
                topic: topic.into(),
                state: Load::Ready(NewsData {
                    topic: topic.into(),
                    stale: age >= Feed::News.ttl(),
                    articles: interleave_articles(articles),
                }),
            })
        }
        _ => None,
    }
}

pub(crate) fn hub_rates(dir: &Path, s: &Settings, cached: bool) -> Result<Rates, String> {
    hub_rates_for(dir, s, cached, i18n::language())
}

pub(crate) fn hub_rates_for(dir: &Path, s: &Settings, cached: bool, ui_lang: i18n::Language) -> Result<Rates, String> {
    let feeds = shared::in_dir(dir);
    let ends = Endpoints::default();
    let client = client();
    let cancel = CancelToken::new();
    let base = if s.hub_rates.base.is_empty() { &s.currency_quote } else { &s.hub_rates.base };
    let symbols = s.hub_rates.selection(&s.currency_base, base);
    let crypto: Vec<_> = symbols.iter().filter(|c| !currency::FIAT_CODES.contains(&c.as_str())).cloned().collect();
    let crypto_data = if crypto.is_empty() {
        None
    } else if cached {
        feeds.peek::<currency::CryptoRates>(rates::CRYPTO_KEY).map(|p| p.0)
    } else {
        rates::crypto_selected(&feeds, &client, &ends, &crypto, std::slice::from_ref(base), false, &cancel, true)
            .ok()
            .map(|p| p.1.value)
    };
    let mut answer = Rates {
        headline: String::new(),
        note: i18n::tr_for(ui_lang, "Unavailable").into(),
        date: String::new(),
        amount: 1.0,
        from: symbols[0].clone(),
        to: base.clone(),
        rows: Vec::new(),
        items: Vec::new(),
    };
    for code in &symbols {
        let converted = if crypto.contains(code) {
            crypto_data
                .as_ref()
                .and_then(|d| currency::convert_crypto(d, 1.0, code, base, &[]).ok())
                .map(|c| (c.result, c.source, String::new(), Some(c.change_24h_percent)))
        } else {
            let data = if cached {
                feeds.peek::<currency::FiatRates>(&rates::fiat_key(&s.currency_provider, code)).map(|p| p.0)
            } else {
                rates::fiat(&feeds, &client, &ends, &s.currency_provider, code, &cancel).ok().map(|p| p.value)
            };
            data.and_then(|d| currency::convert(&d, 1.0, code, base).ok()).map(|c| (c.result, c.source, c.date, None))
        };
        if let Some((value, source, date, change)) = converted {
            answer.rows.push((format!("{code} · {source}"), format_money(value)));
            answer.items.push(RateRow {
                code: code.clone(),
                rate: value,
                quote: base.clone(),
                buy: None,
                sell: None,
                change_24h: change,
            });
            if code == &symbols[0] {
                answer.note = if date.is_empty() { source } else { format!("{source} \u{b7} {date}") };
            }
        } else {
            answer.rows.push((code.clone(), i18n::tr_for(ui_lang, "Unavailable").into()));
        }
    }
    Ok(answer)
}

#[cfg(test)]
mod hub_data_tests {
    use super::*;
    use echo_core::widgets::{Load, Widget};
    use serde_json::json;

    fn folder(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("echo-hub-data-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }
    fn seed(dir: &Path, key: &str, value: serde_json::Value) {
        // A new reader must load a persisted cache, not an in-memory fixture.
        let feeds = SharedFeeds::new(dir, Arc::new(|| 100));
        feeds.get(key, Policy { ttl: 60, keep: 600 }, &[], false, &CancelToken::new(), |_| Ok(value)).unwrap();
    }
    #[test]
    fn hub_rates_read_mixed_saved_quotes_without_fetching_or_promoting_a_stub() {
        let dir = folder("mixed");
        let s = Settings {
            hub_rates: echo_core::hub::RatesChoice {
                symbols: vec!["BTC".into(), "EUR".into(), "ETH".into()],
                base: "UAH".into(),
            },
            ..Settings::default()
        };
        seed(
            &dir,
            "nbu",
            json!({"provider":"nbu","base":"UAH","rates":{"UAH":1.0,"EUR":44.0},"names":{},"cash":{},"date":"fixture-date","source":"NBU"}),
        );
        seed(
            &dir,
            "crypto",
            json!({"prices":{"BTC":{"uah":4200000.5},"ETH":{"uah":120000.0}},"changes":{"BTC":{"uah":2.5}}}),
        );
        let got = hub_rates(&dir, &s, true).unwrap();
        assert_eq!((got.from.as_str(), got.to.as_str()), ("BTC", "UAH"));
        assert_eq!(got.items.iter().map(|r| r.rate).collect::<Vec<_>>(), [4200000.5, 44.0, 120000.0]);
        assert!(got.rows[1].0.contains("NBU"));
        assert!(got.rows[0].0.contains("CoinGecko"));
        let mut missing = s.clone();
        missing.hub_rates.symbols[0] = "UNKNOWN".into();
        let got = hub_rates(&dir, &missing, true).unwrap();
        assert_eq!(got.from, "UNKNOWN");
        assert_eq!(got.items.len(), 2);
        assert_eq!(got.rows[0].1, tr("Unavailable"));
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn weather_and_news_are_ready_from_disk_without_opening_a_panel() {
        let dir = folder("feeds");
        let s = Settings { default_city: "Fixture".into(), news_language: "en".into(), ..Settings::default() };
        let lang = if i18n::language() == i18n::Language::Uk { "uk" } else { "en" };
        seed(
            &dir,
            &forecast_key("Fixture", &s.weather_units, lang),
            json!({"city":"Fixture","country":"X","date":"2026-12-31","day_label":"Thu","temp":7.0,"temp_min":1.0,"temp_max":8.0,"condition":"Clear","weather_code":0,"icon_id":"sun","wind_speed":3.0,"humidity":60,"is_day":true,"sky":{"latitude":49.0,"longitude":24.0,"sunrise":"","sunset":"","code":0,"daily":[]}}),
        );
        seed(
            &dir,
            "news-en-it",
            json!([{"title":"Cached headline","link":"https://example.invalid","source":"Fixture","pub_date":"","description":"","id":"fixture","image_url":"","category":"it"}]),
        );
        assert!(
            matches!(hub_cached(&dir,&s,"weather"),Some(Widget::Weather {state:Load::Ready(w),..}) if w.temp==7.0 && w.sky.longitude==Some(24.0))
        );
        assert!(
            matches!(hub_cached(&dir,&s,"news"),Some(Widget::News {state:Load::Ready(n),..}) if n.articles[0].title=="Cached headline")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn a_ticket_without_cache_contains_no_numbers() {
        let dir = folder("empty");
        let got = hub_rates(&dir, &Settings::default(), true).unwrap();
        assert!(got.items.is_empty());
        assert!(got.rows.iter().all(|(_, v)| v == tr("Unavailable")));
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn project_card_uses_saved_cache_without_scanning_roots() {
        let dir = folder("projects");
        let s = Settings {
            project_roots: dir.join("unavailable-root").to_string_lossy().into_owned(),
            ..Settings::default()
        };
        let mut launcher = ProjectLauncher::new(Some(&dir), &*s.project_roots, &*s.preferred_ide);
        launcher.set_cached(vec![echo_core::projects::ProjectInfo {
            name: "Saved fixture".into(),
            path: "Z:/fixture-only".into(),
            project_type: "Rust".into(),
            ..Default::default()
        }]);
        assert!(
            matches!(hub_cached(&dir,&s,"projects"),Some(Widget::Projects {state:Load::Ready(p)}) if p[0].name=="Saved fixture")
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn hub_cached_ignores_unversioned_052_weather_entry() {
        let dir = folder("legacy-weather");
        let s = Settings { default_city: "Fixture".into(), ..Settings::default() };
        let lang = if i18n::language() == i18n::Language::Uk { "uk" } else { "en" };
        let legacy_key = format!(
            "weather-{:016x}",
            echo_platform::icons::cache::hash(&format!("Fixture|{}|{lang}", s.weather_units))
        );
        seed(
            &dir,
            &legacy_key,
            json!({"city":"Fixture","country":"X","date":"2026-12-30","day_label":"Wed","temp":7.0,"temp_min":1.0,"temp_max":8.0,"condition":"Clear","weather_code":0,"icon_id":"sun","wind_speed":3.0,"humidity":60,"is_day":true}),
        );
        assert!(hub_cached(&dir, &s, "weather").is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
