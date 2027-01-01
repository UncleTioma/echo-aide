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
    let pairs = s.hub_rates.selection(&s.currency_base, &s.currency_quote);
    let is_fiat = |code: &str| currency::FIAT_CODES.contains(&code);

    let mut crypto_symbols: Vec<String> = Vec::new();
    let mut crypto_quotes: Vec<String> = Vec::new();
    for (from, to) in &pairs {
        if is_fiat(from) && is_fiat(to) {
            continue;
        }
        for sym in [from, to] {
            if !is_fiat(sym) && !crypto_symbols.contains(sym) {
                crypto_symbols.push(sym.clone());
            }
        }
        let mut added_fiat = false;
        for q in [to, from] {
            if is_fiat(q) {
                added_fiat = true;
                if !crypto_quotes.contains(q) {
                    crypto_quotes.push(q.clone());
                }
            }
        }
        if !added_fiat && !crypto_quotes.iter().any(|q| q == "USD") {
            crypto_quotes.push("USD".into());
        }
    }

    let crypto_data = if crypto_symbols.is_empty() {
        None
    } else if cached {
        feeds.peek::<currency::CryptoRates>(rates::CRYPTO_KEY).map(|p| p.0)
    } else {
        rates::crypto_selected(&feeds, &client, &ends, &crypto_symbols, &crypto_quotes, false, &cancel, true)
            .ok()
            .map(|p| p.1.value)
    };

    let mut fiat_cache: HashMap<String, Option<currency::FiatRates>> = HashMap::new();
    let mut answer = Rates {
        headline: String::new(),
        note: i18n::tr_for(ui_lang, "Unavailable").into(),
        date: String::new(),
        amount: 1.0,
        from: pairs[0].0.clone(),
        to: pairs[0].1.clone(),
        rows: Vec::new(),
        items: Vec::new(),
    };
    let mut sources: Vec<String> = Vec::new();
    let mut main_date = String::new();
    for (i, (from, to)) in pairs.iter().enumerate() {
        let converted = if !is_fiat(from) || !is_fiat(to) {
            crypto_data
                .as_ref()
                .and_then(|d| currency::convert_crypto(d, 1.0, from, to, &[]).ok())
                .map(|c| (c.result, c.source, String::new(), Some(c.change_24h_percent)))
        } else {
            let key = rates::fiat_key(&s.currency_provider, from);
            let data = fiat_cache.entry(key.clone()).or_insert_with(|| {
                if cached {
                    feeds.peek::<currency::FiatRates>(&key).map(|p| p.0)
                } else {
                    rates::fiat(&feeds, &client, &ends, &s.currency_provider, from, &cancel).ok().map(|p| p.value)
                }
            });
            data.as_ref()
                .and_then(|d| currency::convert(d, 1.0, from, to).ok())
                .map(|c| (c.result, c.source, c.date, None))
        };
        let label = format!("{from} \u{2192} {to}");
        if let Some((value, source, date, change)) = converted {
            answer.rows.push((label, echo_core::hub::format_rate(value)));
            answer.items.push(RateRow {
                code: from.clone(),
                rate: value,
                quote: to.clone(),
                buy: None,
                sell: None,
                change_24h: change,
            });
            if !source.is_empty() && !sources.contains(&source) {
                sources.push(source);
            }
            if i == 0 {
                main_date = date;
            }
        } else {
            answer.rows.push((label, i18n::tr_for(ui_lang, "Unavailable").into()));
        }
    }
    if !sources.is_empty() {
        answer.note = if sources.len() == 1 && !main_date.is_empty() {
            format!("{} \u{b7} {main_date}", sources[0])
        } else {
            sources.join(" \u{b7} ")
        };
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
                pairs: vec![("BTC".into(), "UAH".into()), ("EUR".into(), "UAH".into()), ("ETH".into(), "UAH".into())],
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
        assert_eq!(
            got.rows,
            [
                ("BTC \u{2192} UAH".into(), "4\u{a0}200\u{a0}000".into()),
                ("EUR \u{2192} UAH".into(), "44.00".into()),
                ("ETH \u{2192} UAH".into(), "120\u{a0}000".into()),
            ]
        );
        assert_eq!(got.note, "CoinGecko \u{b7} NBU");
        let mut missing = s.clone();
        missing.hub_rates.pairs[0].0 = "UNKNOWN".into();
        let got = hub_rates(&dir, &missing, true).unwrap();
        assert_eq!(got.from, "UNKNOWN");
        assert_eq!(got.items.len(), 2);
        assert_eq!(got.rows[0].1, tr("Unavailable"));
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn hub_rates_deduplicate_sources_and_format_ticket_values() {
        let dir = folder("dedup-sources");
        let s = Settings {
            currency_provider: "any".into(),
            hub_rates: echo_core::hub::RatesChoice {
                pairs: vec![("BTC".into(), "USD".into()), ("EUR".into(), "USD".into()), ("ETH".into(), "USD".into())],
            },
            ..Settings::default()
        };
        seed(
            &dir,
            "exchange-EUR",
            json!({"provider":"any","base":"EUR","rates":{"EUR":1.0,"USD":0.92},"names":{},"cash":{},"date":"2026-12-26","source":"ExchangeRate API"}),
        );
        seed(
            &dir,
            "crypto",
            json!({"prices":{"BTC":{"usd":49078.4},"ETH":{"usd":3450.25}},"changes":{"BTC":{"usd":1.5}}}),
        );
        let got = hub_rates(&dir, &s, true).unwrap();
        assert_eq!(got.note, "CoinGecko \u{b7} ExchangeRate API");
        assert_eq!(
            got.rows,
            [
                ("BTC \u{2192} USD".into(), "49\u{a0}078".into()),
                ("EUR \u{2192} USD".into(), "1.09".into()),
                ("ETH \u{2192} USD".into(), "3\u{a0}450.25".into()),
            ]
        );
        std::fs::remove_dir_all(dir).unwrap();
    }
    #[test]
    fn hub_rates_support_three_independent_pairs_with_distinct_quotes_and_bases() {
        let dir = folder("independent-pairs");
        let s = Settings {
            currency_provider: "any".into(),
            hub_rates: echo_core::hub::RatesChoice {
                pairs: vec![("ETH".into(), "USD".into()), ("USD".into(), "UAH".into()), ("UAH".into(), "PLN".into())],
            },
            ..Settings::default()
        };
        seed(&dir, "crypto", json!({"prices":{"ETH":{"usd":3450.25}},"changes":{"ETH":{"usd":1.5}}}));
        seed(
            &dir,
            "exchange-USD",
            json!({"provider":"any","base":"USD","rates":{"USD":1.0,"UAH":0.024},"names":{},"cash":{},"date":"2026-12-26","source":"ExchangeRate API"}),
        );
        seed(
            &dir,
            "exchange-UAH",
            json!({"provider":"any","base":"UAH","rates":{"UAH":1.0,"PLN":10.4},"names":{},"cash":{},"date":"2026-12-26","source":"ExchangeRate API"}),
        );
        let got = hub_rates(&dir, &s, true).unwrap();
        assert_eq!((got.from.as_str(), got.to.as_str()), ("ETH", "USD"));
        assert_eq!(got.rows[0].0, "ETH \u{2192} USD");
        assert_eq!(got.rows[0].1, "3\u{a0}450.25");
        assert_eq!(got.rows[1].0, "USD \u{2192} UAH");
        assert_eq!(got.rows[2].0, "UAH \u{2192} PLN");
        assert_eq!(got.items.len(), 3);
        assert_eq!(got.note, "CoinGecko \u{b7} ExchangeRate API");

        let crypto_dir = folder("independent-pairs-crypto");
        let s_crypto_target = Settings {
            hub_rates: echo_core::hub::RatesChoice {
                pairs: vec![("USD".into(), "BTC".into()), ("ETH".into(), "BTC".into())],
            },
            ..Settings::default()
        };
        seed(&crypto_dir, "crypto", json!({"prices":{"BTC":{"usd":100000.0},"ETH":{"usd":4000.0}},"changes":{}}));
        let got_crypto = hub_rates(&crypto_dir, &s_crypto_target, true).unwrap();
        assert_eq!(
            got_crypto.rows,
            [("USD \u{2192} BTC".into(), "0.000010".into()), ("ETH \u{2192} BTC".into(), "0.040000".into())]
        );
        std::fs::remove_dir_all(crypto_dir).unwrap();

        let s_same_from = Settings {
            currency_provider: "any".into(),
            hub_rates: echo_core::hub::RatesChoice {
                pairs: vec![("USD".into(), "GBP".into()), ("USD".into(), "UAH".into())],
            },
            ..Settings::default()
        };
        let got_same_from = hub_rates(&dir, &s_same_from, true).unwrap();
        assert_eq!(got_same_from.rows[0], ("USD \u{2192} GBP".into(), tr("Unavailable").into()));
        assert_eq!(got_same_from.rows[1].0, "USD \u{2192} UAH");
        assert_eq!(got_same_from.items.len(), 1);
        assert_eq!(got_same_from.items[0].quote, "UAH");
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
