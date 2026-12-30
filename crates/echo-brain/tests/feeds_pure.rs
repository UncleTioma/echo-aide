use echo_brain::feeds::{input::*, system::*, weather::*};
use echo_brain::http::{HttpClient, HttpConfig};
use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Deserialize, Debug)]
struct InputCase {
    input: String,
    amount: f64,
    from_code: String,
    to: String,
    matched: bool,
}
fn input_cases(name: &str) {
    let mut all: BTreeMap<String, Vec<InputCase>> =
        serde_json::from_str(include_str!("data/feeds/go_input_cases.json")).unwrap();
    let cases = all.remove(name).unwrap();
    for (i, c) in cases.into_iter().enumerate() {
        let result = match name {
            "TestParseCurrencyQuery" => parse_currency_query(&c.input, false),
            "TestParseCurrencyQueryStrict" => parse_currency_query(&c.input, true),
            "TestParseCryptoInput" => parse_crypto_input(&c.input, false),
            "TestParseCryptoInputStrict" => parse_crypto_input(&c.input, true),
            "TestParseCurrencyAndCryptoSlash" => {
                if i < 16 {
                    parse_currency_slash(&c.input, &["KZT".into()])
                } else {
                    parse_crypto_slash(&c.input, &[], &[])
                }
            }
            _ => panic!("unknown mapping"),
        };
        assert_eq!(result.is_some(), c.matched, "{name}: {c:?}; got {result:?}");
        if let Some(q) = result {
            assert_eq!((q.amount, q.from, q.to), (c.amount, c.from_code, c.to), "{name}: {}", c.input);
        }
    }
}
#[test]
fn parse_currency_query_go() {
    input_cases("TestParseCurrencyQuery");
}
#[test]
fn parse_currency_query_strict_go() {
    input_cases("TestParseCurrencyQueryStrict");
}
#[test]
fn parse_crypto_input_go() {
    input_cases("TestParseCryptoInput");
}
#[test]
fn parse_crypto_input_strict_go() {
    input_cases("TestParseCryptoInputStrict");
}
#[test]
fn parse_currency_and_crypto_slash_go() {
    input_cases("TestParseCurrencyAndCryptoSlash");
}
#[test]
fn normalize_currency_code_go() {
    for (a, b) in [("$", "USD"), ("€", "EUR"), ("грн", "UAH")] {
        assert_eq!(normalize_code(a), b);
    }
}
#[test]
fn weather_service_cache_go() {
    let mut cache = BTreeMap::from([(
        "київ".into(),
        Coordinates { latitude: 50.45, longitude: 30.52, name: "Київ".into(), country: "Україна".into() },
    )]);
    let client = HttpClient::new(&HttpConfig::default());
    let c = resolve_coordinates(&client, "http://127.0.0.1:0", &mut cache, "Київ", "uk").unwrap();
    assert_eq!((c.latitude, c.longitude), (50.45, 30.52));
    assert!(resolve_coordinates(&client, "http://127.0.0.1:0", &mut cache, " ", "en").is_err());
}
#[test]
fn interpret_weather_code_go() {
    for (code, expected) in [
        (0, "Ясно"),
        (1, "Переважно ясно"),
        (2, "Часткова хмарність"),
        (3, "Похмуро"),
        (61, "Дощ"),
        (71, "Снігопад"),
        (95, "Гроза"),
    ] {
        assert_eq!(condition(code, "uk"), expected);
    }
    for code in [0, 1, 2, 3, 45, 48, 51, 53, 55, 61, 63, 65, 66, 67, 71, 73, 75, 77, 80, 81, 82, 85, 86, 95, 96, 99, -1]
    {
        assert!(!condition(code, "en").is_empty());
        assert!(!icon_id(code, true).is_empty());
        assert!(!icon_id(code, false).is_empty());
    }
    assert_eq!(icon_id(0, false), "moon");
    assert_eq!(condition(999, "en"), "Variable clouds");
}
#[test]
fn parse_target_day_go() {
    let times = ["2026-09-20", "2026-09-21", "2026-09-22", "2026-09-23"].map(str::to_string);
    for (input, index, label) in [
        ("", 0, "Сьогодні"),
        ("today", 0, "Сьогодні"),
        ("завтра", 1, "Завтра"),
        ("tomorrow", 1, "Завтра"),
        ("післязавтра", 2, "Післязавтра"),
        ("2026-09-22", 2, "Післязавтра"),
    ] {
        assert_eq!(target_day(input, &times, "uk"), (index, label.into()));
    }
    assert_eq!(target_day("wednesday", &times, "en"), (3, "wednesday".into()));
    assert_eq!(target_day("пн", &times, "uk"), (1, "Завтра".into()));
    assert_eq!(target_day("nonsense", &times, "en"), (0, "Today".into()));
}
#[test]
fn geocode_candidates_go() {
    for (input, want) in [
        ("ньюйорку", "нью-йорк"),
        ("нью йорку", "нью йорк"),
        ("нью-йорку", "нью-йорк"),
        ("Нью Йорк", "нью-йорк"),
        ("сан франциско", "сан-франциско"),
        ("києві", "київ"),
        ("львові", "львів"),
        ("харкові", "харків"),
        ("Одесі", "одеса"),
        ("чорнівцях", "чернівці"),
        ("ньюйорк", "нью-йорк"),
        ("сумах", "суми"),
        ("лондоні", "лондон"),
    ] {
        assert!(geocode_candidates(input).contains(&want.into()), "{input}: {:?}", geocode_candidates(input));
    }
    assert_eq!(geocode_candidates("Одесі")[0], "одеса");
    assert_eq!(geocode_candidates("Київ")[0], "київ");
    assert!(geocode_candidates("  ").is_empty());
    for q in ["одесі", "Одеса", "сумах", "Чорнівцях", "ньюйорк", "Нью Йорку", "ужгороді", "івано-франківську"]
    {
        assert!(builtin_city(q).is_some(), "{q}");
    }
    let c = builtin_city("одесі").unwrap();
    assert_eq!((c.name.as_str(), c.country.as_str()), ("Одеса", "Україна"));
}
#[test]
fn forecast_and_geocoding_fixtures() {
    let cities = parse_geocoding(include_bytes!("data/feeds/geocoding.json")).unwrap();
    assert_eq!(cities[0].name, "London");
    assert!(parse_geocoding(br#"{}"#).unwrap().is_empty());
    let c = builtin_city("Київ").unwrap();
    let bytes = include_bytes!("data/feeds/forecast.json");
    let current = parse_forecast(bytes, &c, "today", "en").unwrap();
    assert_eq!(current.temp, 18.5);
    assert_eq!(current.condition, "Partly cloudy");
    assert_eq!(current.humidity, 63);
    let tomorrow = parse_forecast(bytes, &c, "tomorrow", "uk").unwrap();
    assert_eq!((tomorrow.temp, tomorrow.temp_min, tomorrow.temp_max), (17.0, 10.0, 17.0));
    assert_eq!(tomorrow.condition, "Дощ");
    let mut bad: serde_json::Value = serde_json::from_slice(bytes).unwrap();
    bad["daily"]["temperature_2m_min"] = serde_json::json!([]);
    assert!(parse_forecast(&serde_json::to_vec(&bad).unwrap(), &c, "tomorrow", "en").is_err());
    assert!(parse_forecast(b"{}", &c, "today", "en").is_err());
}
#[test]
fn network_rates_go() {
    let old = BTreeMap::from([
        (1, Counters { incoming: 1000, outgoing: 2000 }),
        (2, Counters { incoming: 3000, outgoing: 4000 }),
    ]);
    let current = BTreeMap::from([
        (1, Counters { incoming: 5000, outgoing: 3000 }),
        (2, Counters { incoming: 100, outgoing: 10 }),
        (3, Counters { incoming: 999999, outgoing: 0 }),
    ]);
    assert_eq!(network_rates(&old, &current, 2.0), Some(NetworkRates { download_bps: 2000.0, upload_bps: 500.0 }));
    for interval in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(network_rates(&old, &current, interval).is_none());
    }
}
#[test]
fn pure_system_values() {
    assert_eq!(percent(8.0, 16.0), 50.0);
    assert_eq!(ring_fraction(150.0), 1.0);
    assert_eq!(bars(50.0, 10), 5);
    assert_eq!(percent(f64::NAN, 1.0), 0.0);
    assert_eq!(percent(1.0, 0.0), 0.0);
    assert_eq!(format_percent(32.4), "32%");
    assert_eq!(format_rate(1048576.0), "1.0 MB/s");
    assert_eq!(format_rate(2048.0), "2 KB/s");
    assert_eq!(format_rate(-1.0), "0 B/s");
    assert_eq!(cpu_percent((100, 200, 100), (120, 250, 150), 0.0), 80.0);
    assert_eq!(cpu_percent((1, 2, 3), (1, 2, 3), 23.0), 23.0);
    assert_eq!(cpu_percent((100, 200, 300), (1, 2, 3), 23.0), 23.0);
    for (text, result) in
        [("Reply time=12ms", Some(12.0)), ("час<1мс", Some(1.0)), ("time=1,5ms", Some(1.5)), ("Timed out", None)]
    {
        assert_eq!(parse_ping(text), result);
    }
    let mut reply = [0u8; 12];
    reply[8..12].copy_from_slice(&42u32.to_le_bytes());
    assert_eq!(parse_icmp_reply(&reply), Some(42.0));
    reply[4] = 1;
    assert_eq!(parse_icmp_reply(&reply), None);
    assert_eq!(parse_icmp_reply(&[]), None);
    let gpu = parse_gpu_csv("NVIDIA Test, 52, 1024, 8192, 60\nsecond, 0, 0, 1, 0").unwrap();
    assert_eq!(gpu.utilization, 52.0);
    assert_eq!(gpu.memory_total_mb, 8192.0);
    for text in ["NVIDIA, NaN, 1, 2, 3", "NVIDIA, 101, 1, 2, 3", "garbage"] {
        assert!(parse_gpu_csv(text).is_none());
    }
}
