use echo_brain::feeds::{cache::*, currency::*, weather::*};
use echo_brain::http::{HttpClient, HttpConfig, HttpError};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread,
    time::Duration,
};

struct Mock {
    url: String,
    hits: Arc<Mutex<Vec<String>>>,
    fail: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    thread: Option<thread::JoinHandle<()>>,
}
impl Mock {
    fn new() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let hits = Arc::new(Mutex::new(Vec::new()));
        let fail = Arc::new(AtomicBool::new(false));
        let stop = Arc::new(AtomicBool::new(false));
        let (h, f, s) = (hits.clone(), fail.clone(), stop.clone());
        let thread = thread::spawn(move || {
            for stream in listener.incoming() {
                if s.load(Ordering::SeqCst) {
                    break;
                }
                let mut stream = stream.unwrap();
                stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                let mut request = Vec::new();
                let mut buf = [0; 1024];
                while !request.windows(4).any(|b| b == b"\r\n\r\n") {
                    match stream.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => request.extend_from_slice(&buf[..n]),
                    }
                }
                let request = String::from_utf8(request).unwrap();
                let line = request.lines().next().unwrap_or("");
                assert!(line.starts_with("GET "), "{line}");
                let path = line.split_whitespace().nth(1).unwrap().to_string();
                h.lock().unwrap().push(path.clone());
                let fixture = match path.split('?').next().unwrap() {
                    "/nbu" => Some(include_str!("data/feeds/nbu.json")),
                    "/privat" => Some(include_str!("data/feeds/privat.json")),
                    p if p.starts_with("/er/") => Some(include_str!("data/feeds/exchange.json")),
                    "/simple/price" => Some(include_str!("data/feeds/crypto.json")),
                    "/coins/markets" => Some(include_str!("data/feeds/crypto_list.json")),
                    "/search" => Some(include_str!("data/feeds/crypto_search.json")),
                    "/geo" => Some(include_str!("data/feeds/geocoding.json")),
                    "/forecast" => Some(include_str!("data/feeds/forecast.json")),
                    "/malformed" => Some("{"),
                    _ => None,
                };
                let (status, body) = if f.load(Ordering::SeqCst) {
                    (503, "offline")
                } else if let Some(fixture) = fixture {
                    (200, fixture)
                } else {
                    (404, "missing")
                };
                let response=format!("HTTP/1.1 {status} Test\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len());
                let _ = stream.write_all(response.as_bytes());
            }
        });
        Self { url, hits, fail, stop, thread: Some(thread) }
    }
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.url)
    }
    fn hits(&self) -> usize {
        self.hits.lock().unwrap().len()
    }
    fn client(&self) -> HttpClient {
        HttpClient::new(&HttpConfig {
            connect_timeout: Duration::from_secs(2),
            idle_timeout: Duration::from_secs(2),
            total_timeout: Some(Duration::from_secs(5)),
            ..HttpConfig::default()
        })
    }
}
impl Drop for Mock {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.url.trim_start_matches("http://"));
        if let Some(t) = self.thread.take() {
            t.join().unwrap();
        }
    }
}
fn near(actual: f64, expected: f64) {
    assert!((actual - expected).abs() < 1e-6, "{actual} != {expected}");
}
#[test]
fn currency_providers_and_any_pair_go() {
    let m = Mock::new();
    let c = m.client();
    let nbu = fetch_nbu(&c, &m.url("/nbu"), Some(&m.url("/privat"))).unwrap();
    let n = convert(&nbu, 100.0, "EUR", "PLN").unwrap();
    near(n.rate, 4.4);
    assert_eq!(n.source, "NBU / PrivatBank");
    let privat = fetch_privat(&c, &m.url("/privat")).unwrap();
    let p = convert(&privat, 10.0, "USD", "UAH").unwrap();
    near(p.rate, 41.5);
    assert_eq!(p.source, "PrivatBank");
    assert_eq!(p.main_rates[0].cash_rate.as_ref().unwrap().buy, 41.2);
    let config = Config::new("any", "EUR", "JPY", "BTC", "EUR");
    let er = fetch_exchange(&c, &m.url("/er/%s"), &config.base).unwrap();
    let (from, to) = config.pair("", "", false);
    let e = convert(&er, 1.0, &from, &to).unwrap();
    near(e.rate, 165.0);
    assert_eq!(e.source, "ExchangeRate API");
    assert_eq!(e.main_rates[0].code, "EUR");
    near(e.main_rates[0].rate, 165.0);
    near(convert(&er, 2.0, "GBP", "USD").unwrap().rate, 1.1 / 0.85);
}
#[test]
fn coingecko_crypto_provider_go() {
    let m = Mock::new();
    let c = m.client();
    let mut coins = default_crypto_options();
    let custom = resolve_coin(&c, &m.url, "KAS", &[]).unwrap();
    assert_eq!(custom.id, "kaspa");
    coins.push(custom);
    let quotes = vec!["EUR".into()];
    let rates = fetch_crypto(&c, &m.url, &coins, &quotes).unwrap();
    let btc = convert_crypto(&rates, 1.0, "BTC", "EUR", &[]).unwrap();
    near(btc.rate, 86000.0);
    near(btc.change_24h_percent, 2.1);
    assert_eq!(btc.source, "CoinGecko");
    near(convert_crypto(&rates, 100.0, "KAS", "EUR", &[]).unwrap().result, 13.6);
    near(convert_crypto(&rates, 1.0, "BTC", "ETH", &[]).unwrap().rate, 95000.0 / 3200.0);
    near(convert_crypto(&rates, 95000.0, "USD", "BTC", &[]).unwrap().result, 1.0);
    near(convert_crypto(&rates, 1.0, "BTC", "BTC", &[]).unwrap().rate, 1.0);
    let display = main_cryptos(&rates, "BTC", "EUR", &coins);
    assert_eq!(display[0].symbol, "BTC");
    near(display[0].price_quote, 86000.0);
    let entry = Entry { timestamp: 1, value: rates };
    m.fail.store(true, Ordering::SeqCst);
    let (preserved, cached) =
        refresh(Some(&entry), 9999, Feed::Crypto, false, || fetch_crypto(&c, &m.url, &coins, &quotes)).unwrap();
    assert!(cached.stale);
    assert_eq!(preserved.timestamp, 1);
    near(convert_crypto(&cached.value, 1.0, "BTC", "EUR", &[]).unwrap().rate, 86000.0);
    let request = m.hits.lock().unwrap().iter().find(|p| p.starts_with("/simple/price")).unwrap().clone();
    assert!(request.contains("include_24hr_change=true"));
    assert!(request.contains("eur%2Cuah%2Cusd"));
}
#[derive(Default)]
struct Disk(BTreeMap<String, Vec<u8>>);
impl CacheStore for Disk {
    fn read(&self, key: &str) -> std::io::Result<Option<Vec<u8>>> {
        Ok(self.0.get(key).cloned())
    }
    fn write(&mut self, key: &str, bytes: &[u8]) -> std::io::Result<()> {
        self.0.insert(key.into(), bytes.into());
        Ok(())
    }
}
#[test]
fn fiat_list_fetch_cache_and_offline_fallback_go() {
    let m = Mock::new();
    let c = m.client();
    let mut store = Disk::default();
    let (entry, first) = refresh_list(None, 100000, Feed::FiatList, default_fiat_options, || {
        fetch_fiat_list(&c, &m.url("/nbu"), &m.url("/er/%s"))
    })
    .unwrap();
    let names: BTreeMap<_, _> = first.value.iter().map(|i| (i.code.as_str(), i.name.as_str())).collect();
    assert_eq!(names["USD"], "Долар США");
    assert!(!names["UAH"].is_empty());
    assert_eq!(names["KZT"], "KZT");
    assert_eq!(names["AED"], "AED");
    assert_eq!(m.hits(), 2);
    save(&mut store, "fiat-list", &entry).unwrap();
    let disk: Entry<Vec<CurrencyOption>> = load(&store, "fiat-list").unwrap().unwrap();
    let (_, again) = refresh_list(Some(&disk), 100001, Feed::FiatList, default_fiat_options, || {
        panic!("fresh cache must avoid HTTP")
    })
    .unwrap();
    assert_eq!(again.value, first.value);
    assert_eq!(m.hits(), 2);
    m.fail.store(true, Ordering::SeqCst);
    let (_, stale) = refresh_list(Some(&disk), 190000, Feed::FiatList, default_fiat_options, || {
        fetch_fiat_list(&c, &m.url("/nbu"), &m.url("/er"))
    })
    .unwrap();
    assert!(stale.stale);
    assert_eq!(stale.value, first.value);
    let (_, defaults) = refresh_list(None, 190000, Feed::FiatList, default_fiat_options, || {
        fetch_fiat_list(&c, &m.url("/nbu"), &m.url("/er"))
    })
    .unwrap();
    assert!(defaults.stale);
    assert!(!defaults.value.is_empty());
}
#[test]
fn crypto_list_fetch_cache_and_offline_fallback_go() {
    let m = Mock::new();
    let c = m.client();
    let mut store = Disk::default();
    let (entry, first) =
        refresh_list(None, 100000, Feed::CryptoList, default_crypto_options, || fetch_crypto_list(&c, &m.url)).unwrap();
    assert_eq!(first.value.len(), 4);
    assert_eq!(first.value[0].symbol, "BTC");
    assert_eq!((first.value[2].symbol.as_str(), first.value[2].id.as_str()), ("SUI", "sui"));
    assert_eq!(m.hits(), 1);
    assert!(
        m.hits.lock().unwrap()[0].contains("vs_currency=usd&order=market_cap_desc&per_page=250&page=1&sparkline=false")
    );
    save(&mut store, "crypto-list", &entry).unwrap();
    let disk: Entry<Vec<CryptoOption>> = load(&store, "crypto-list").unwrap().unwrap();
    let (_, again) = refresh_list(Some(&disk), 100001, Feed::CryptoList, default_crypto_options, || {
        panic!("disk cache must avoid HTTP")
    })
    .unwrap();
    assert_eq!(again.value, first.value);
    assert_eq!(m.hits(), 1);
    m.fail.store(true, Ordering::SeqCst);
    let (_, stale) =
        refresh_list(Some(&disk), 190000, Feed::CryptoList, default_crypto_options, || fetch_crypto_list(&c, &m.url))
            .unwrap();
    assert!(stale.stale);
    assert_eq!(stale.value, first.value);
    let (_, defaults) =
        refresh_list(None, 190000, Feed::CryptoList, default_crypto_options, || fetch_crypto_list(&c, &m.url)).unwrap();
    assert_eq!(defaults.value[0].symbol, "BTC");
    assert!(defaults.stale);
}
#[test]
fn single_currency_uses_configured_quote_or_base_fallback_go() {
    let m = Mock::new();
    let c = m.client();
    let cfg = Config::new("any", "USD", "EUR", "SOL", "EUR");
    let er = fetch_exchange(&c, &m.url("/er"), "USD").unwrap();
    for (from, to) in [("GBP", "EUR"), ("EUR", "USD")] {
        let pair = cfg.pair(from, "", false);
        assert_eq!(pair, (from.into(), to.into()));
        assert!(convert(&er, 100.0, &pair.0, &pair.1).is_ok());
    }
    let rates = fetch_crypto(&c, &m.url, &default_crypto_options(), &["eur".into()]).unwrap();
    let pair = cfg.pair("ETH", "", true);
    assert_eq!(pair, ("ETH".into(), "EUR".into()));
    assert!(convert_crypto(&rates, 2.0, &pair.0, &pair.1, &[]).is_ok());
}
#[test]
fn open_meteo_fetch_paths() {
    let m = Mock::new();
    let c = m.client();
    let mut cache = BTreeMap::new();
    let city = resolve_coordinates(&c, &m.url("/geo"), &mut cache, "London", "en").unwrap();
    assert_eq!(city.name, "London");
    assert_eq!(m.hits(), 1);
    resolve_coordinates(&c, &m.url("/geo"), &mut cache, " london ", "en").unwrap();
    assert_eq!(m.hits(), 1);
    let forecast = fetch_forecast(&c, &m.url("/forecast"), &city, "tomorrow", "en").unwrap();
    assert_eq!(forecast.temp, 17.0);
    assert!(m.hits.lock().unwrap()[1].contains("latitude=51.5085&longitude=-0.1257"));
    let cities = search_cities(&c, &m.url("/geo"), "New York", "uk", 5).unwrap();
    assert_eq!(cities.len(), 1);
    assert!(m.hits.lock().unwrap()[2].contains("name=New%20York&count=5&language=uk"));
}
#[test]
fn malformed_and_status_errors() {
    let m = Mock::new();
    let c = m.client();
    assert!(matches!(fetch_nbu(&c, &m.url("/malformed"), None), Err(HttpError::Protocol(_))));
    m.fail.store(true, Ordering::SeqCst);
    assert!(matches!(fetch_privat(&c, &m.url("/privat")), Err(HttpError::Status { status: 503, .. })));
    assert!(refresh::<FiatRates>(None, 100, Feed::Nbu, false, || fetch_nbu(&c, &m.url("/nbu"), None)).is_err());
}

#[test]
fn hub_crypto_fetches_only_selected_symbols_and_quotes_and_reuses_ttl() {
    use echo_brain::feeds::{rates, shared::SharedFeeds};
    use echo_brain::http::CancelToken;
    let m = Mock::new();
    let dir = std::env::temp_dir().join(format!("echo-hub-selected-{}", std::process::id()));
    let feeds = SharedFeeds::new(&dir, Arc::new(|| 100));
    let ends = rates::Endpoints { coingecko: m.url.clone(), ..Default::default() };
    let client = HttpClient::new(&HttpConfig::default());
    for _ in 0..2 {
        rates::crypto_selected(
            &feeds,
            &client,
            &ends,
            &["BTC".into()],
            &["EUR".into()],
            false,
            &CancelToken::new(),
            true,
        )
        .unwrap();
    }
    let hits = m.hits.lock().unwrap();
    assert_eq!(hits.len(), 1);
    assert!(hits[0].contains("ids=bitcoin"));
    assert!(hits[0].contains("vs_currencies=eur"));
    assert!(!hits[0].contains("ethereum") && !hits[0].contains("usd") && !hits[0].contains("uah"));
    std::fs::remove_dir_all(dir).unwrap();
}
