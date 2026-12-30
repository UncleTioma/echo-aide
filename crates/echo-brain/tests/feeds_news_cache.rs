use echo_brain::{
    feeds::{cache::*, currency::*, news::*},
    http::{HttpClient, HttpConfig, HttpError},
};
use std::{cell::RefCell, collections::BTreeMap};

#[test]
fn parse_feed_xml_rss_go() {
    let articles = parse_feed(include_bytes!("data/feeds/rss.xml"), "Mezha.Media", "it", "uk", 1800000000).unwrap();
    assert_eq!(articles.len(), 1);
    let a = &articles[0];
    assert_eq!(a.title, "Новий ШІ процесор від Intel");
    assert_eq!(a.source, "Mezha.Media");
    assert_eq!(a.image_url, "https://mezha.media/wp-content/uploads/intel.jpg");
    assert_eq!(a.description, "Компанія Intel представила нову лінійку процесорів Lunar Lake.");
    assert_eq!(a.pub_date, "25.09 14:00");
}
#[test]
fn parse_feed_xml_atom_go() {
    let articles = parse_feed(include_bytes!("data/feeds/atom.xml"), "OpenAI", "ai", "en", 1800000000).unwrap();
    assert_eq!(articles.len(), 1);
    assert_eq!(articles[0].title, "OpenAI announces GPT-5 Preview");
    assert_eq!(articles[0].link, "https://openai.com/news/gpt-5");
}
struct FakeRaw {
    requested: RefCell<Vec<String>>,
}
impl RawGet for FakeRaw {
    fn get(&self, _: &HttpClient, url: &str) -> echo_brain::feeds::Result<Vec<u8>> {
        self.requested.borrow_mut().push(url.into());
        Ok(include_bytes!("data/feeds/rss.xml").to_vec())
    }
}
#[test]
fn get_news_for_lang_selects_language_feeds_go() {
    let c = HttpClient::new(&HttpConfig::default());
    let raw = FakeRaw { requested: RefCell::new(vec![]) };
    for (lang, names) in
        [("en", ["The Verge", "Ars Technica", "Hacker News"]), ("uk", ["Mezha.Media", "ITC.ua", "DOU"])]
    {
        let list = sources("it", lang);
        let articles = fetch_news(&c, &raw, &list, "it", lang, 1800000000).unwrap();
        assert_eq!(articles.len(), 3);
        assert_eq!(list.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), names);
        assert!(articles.iter().all(|a| names.contains(&a.source.as_str())));
        assert_eq!(*raw.requested.borrow(), list.iter().map(|s| s.url.clone()).collect::<Vec<_>>());
        raw.requested.borrow_mut().clear();
    }
    assert_eq!(sources("missing", "en"), sources("it", "en"));
    assert_eq!(sources("it", "unknown"), sources("it", "en"));
    assert_eq!(sources("ua", "en"), sources("ua", "uk"));
    for lang in ["en", "uk"] {
        for cat in ["it", "ai", "ua", "science", "business", "gaming", "world"] {
            assert!(!sources(cat, lang).is_empty());
        }
    }
}
#[test]
fn feed_limits_images_entities_and_invalid_xml() {
    let item="<item><title>A &amp; B</title><link>https://test/</link><description><![CDATA[<img src='image.jpg'><p>Hello &amp; world</p>]]></description><media:thumbnail url='thumb.jpg'/></item>";
    let text = format!("<rss xmlns:media='m'><channel>{}</channel></rss>", item.repeat(20));
    let articles = parse_feed(text.as_bytes(), "source", "it", "en", 0).unwrap();
    assert_eq!(articles.len(), 15);
    assert_eq!(articles[0].title, "A & B");
    assert_eq!(articles[0].image_url, "thumb.jpg");
    assert_eq!(articles[0].description, "Hello & world");
    let no_link = b"<rss><channel><item><title>bad</title></item></channel></rss>";
    assert!(parse_feed(no_link, "s", "it", "en", 0).unwrap().is_empty());
    assert_eq!(extract_image("<img src='test.jpg'>"), "test.jpg");
    assert_eq!(clean_html(" <b>Text</b>\n  &quot;here&quot; "), "Text \"here\"");
    let long = clean_html(&"ї".repeat(300));
    assert!(long.len() <= 280);
    assert!(long.ends_with("..."));
    for bad in ["<rss>", "<rss><channel></rss>", "<!DOCTYPE rss><rss/>", "<feed><!--", "not XML"] {
        assert!(parse_feed(bad.as_bytes(), "s", "it", "en", 0).is_err(), "{bad}");
    }
    let atom=b"<feed><entry><title>T</title><link rel='self' href='bad'/><link href='good'/><content><![CDATA[<img src='content.jpg'>Text]]></content></entry></feed>";
    let a = parse_feed(atom, "s", "ai", "en", 0).unwrap();
    assert_eq!(a[0].link, "good");
    assert_eq!(a[0].image_url, "content.jpg");
}
#[test]
fn relative_news_dates() {
    let base = 1_790_337_600; // 2026-09-25 12:00:00 UTC.
    assert_eq!(format_pub_date("2026-09-25T12:00:00Z", "en", base), "just now");
    assert_eq!(format_pub_date("2026-09-25T12:00:00Z", "uk", base + 120), "2 хв тому");
    assert_eq!(format_pub_date("Fri, 25 Sep 2026 12:00:00 +0000", "en", base + 7200), "2h ago");
    assert_eq!(format_pub_date("25 Sep 26 12:00 +0000", "en", base + 120), "2m ago");
    assert_eq!(format_pub_date("2026-09-25T14:00:00+0200", "en", base), "just now");
    assert_eq!(format_pub_date("nonsense", "en", base), "nonsense");
    assert_eq!(format_pub_date("", "en", base), "");
}
#[test]
fn json_provider_fixtures_and_invalid_payloads() {
    let nbu = parse_nbu(include_bytes!("data/feeds/nbu.json")).unwrap();
    assert_eq!(nbu.rates["USD"], 41.0);
    assert_eq!(nbu.date, "20.12.2026");
    let privat = parse_privat(include_bytes!("data/feeds/privat.json")).unwrap();
    assert_eq!(privat.rates["USD"], 41.5);
    let er = parse_exchange(include_bytes!("data/feeds/exchange.json"), "USD").unwrap();
    assert_eq!(er.rates["EUR"], 1.0);
    let coins = default_crypto_options();
    let crypto = parse_crypto(include_bytes!("data/feeds/crypto.json"), &coins).unwrap();
    assert_eq!(crypto.prices["BTC"]["eur"], 86000.0);
    assert!(parse_nbu(b"[]").is_err());
    assert!(parse_privat(br#"[{"ccy":"USD","base_ccy":"EUR","buy":"1","sale":"2"}]"#).is_err());
    assert!(parse_privat(br#"[{"ccy":"USD","buy":"NaN","sale":"2"}]"#).is_err());
    assert!(parse_exchange(br#"{"result":"error","rates":{"USD":1}}"#, "USD").is_err());
    assert!(parse_crypto(b"{}", &coins).is_err());
    assert!(convert(&nbu, 1.0, "???", "USD").is_err());
    assert!(convert(&nbu, f64::INFINITY, "USD", "EUR").is_err());
    assert!(convert_crypto(&crypto, 1.0, "???", "USD", &[]).is_err());
    assert_eq!(normalize_provider("PrivatBank"), "privat");
    assert_eq!(normalize_provider("open_er"), "any");
    assert_eq!(normalize_provider("unknown"), "nbu");
}
#[derive(Default)]
struct Store(BTreeMap<String, Vec<u8>>);
impl CacheStore for Store {
    fn read(&self, key: &str) -> std::io::Result<Option<Vec<u8>>> {
        Ok(self.0.get(key).cloned())
    }
    fn write(&mut self, key: &str, bytes: &[u8]) -> std::io::Result<()> {
        self.0.insert(key.into(), bytes.into());
        Ok(())
    }
}
#[test]
fn cache_ttls_roundtrip_failure_preservation_and_recovery() {
    for (feed, ttl) in [
        (Feed::Weather, 900),
        (Feed::Coordinates, 2592000),
        (Feed::Nbu, 3600),
        (Feed::Privat, 1800),
        (Feed::ExchangeRate, 3600),
        (Feed::Crypto, 300),
        (Feed::FiatList, 86400),
        (Feed::CryptoList, 86400),
        (Feed::News, 900),
    ] {
        let entry = Entry { timestamp: 100, value: 42 };
        assert_eq!(feed.ttl(), ttl);
        assert!(!entry.stale(100 + ttl - 1, feed));
        assert!(entry.stale(100 + ttl, feed));
        assert!(entry.stale(99, feed));
    }
    let mut store = Store::default();
    let old = Entry { timestamp: 100, value: 42 };
    save(&mut store, "a", &old).unwrap();
    let roundtrip: Entry<i32> = load(&store, "a").unwrap().unwrap();
    assert_eq!(old, roundtrip);
    assert!(load::<i32>(&store, "missing").unwrap().is_none());
    let (_, fresh) = refresh(Some(&old), 101, Feed::News, false, || panic!("must use cache")).unwrap();
    assert!(!fresh.stale);
    let err = || Err(HttpError::Network("offline".into()));
    let (preserved, stale) = refresh(Some(&old), 10000, Feed::News, false, err).unwrap();
    assert_eq!(preserved, old);
    assert_eq!(stale.value, 42);
    assert!(stale.stale);
    let (updated, recovered) = refresh(Some(&old), 10000, Feed::News, false, || Ok(43)).unwrap();
    assert_eq!(updated.timestamp, 10000);
    assert_eq!(recovered.value, 43);
    assert!(!recovered.stale);
    let (_, forced) = refresh(Some(&old), 101, Feed::News, true, || Ok(44)).unwrap();
    assert_eq!(forced.value, 44);
    assert!(refresh::<i32>(None, 100, Feed::News, false, err).is_err());
    assert!(decode::<i32>(b"not json").is_err());
}

#[test]
fn caller_filesystem_cache_reloads_json() {
    use std::{
        fs,
        path::PathBuf,
        time::{SystemTime, UNIX_EPOCH},
    };
    struct Files(PathBuf);
    impl CacheStore for Files {
        fn read(&self, key: &str) -> std::io::Result<Option<Vec<u8>>> {
            match fs::read(self.0.join(key)) {
                Ok(bytes) => Ok(Some(bytes)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e),
            }
        }
        fn write(&mut self, key: &str, bytes: &[u8]) -> std::io::Result<()> {
            fs::write(self.0.join(key), bytes)
        }
    }
    impl Drop for Files {
        fn drop(&mut self) {
            let _ = fs::remove_file(self.0.join("list.json"));
            let _ = fs::remove_dir(&self.0);
        }
    }
    let stamp = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    let dir = std::env::temp_dir().join(format!("echo-feeds-{}-{stamp}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let mut store = Files(dir.clone());
    let entry = Entry { timestamp: 100, value: default_crypto_options() };
    save(&mut store, "list.json", &entry).unwrap();
    let reloaded: Entry<Vec<CryptoOption>> = load(&Files(dir), "list.json").unwrap().unwrap();
    assert_eq!(reloaded, entry);
}

#[test]
fn coverage_merging_and_language_aliases() {
    use echo_brain::feeds::language;
    for lang in ["uk-UA", " UA ", "Ukrainian", "українська"] {
        assert_eq!(language(lang), "uk");
        assert_eq!(sources("it", lang), sources("it", "uk"));
        assert_eq!(echo_brain::feeds::weather::condition(0, lang), "Ясно");
    }
    let fiat = parse_nbu(include_bytes!("data/feeds/nbu.json")).unwrap();
    assert!(fiat.covers("USD", "UAH"));
    assert!(!fiat.covers("JPY", "UAH"));
    let er = parse_exchange(include_bytes!("data/feeds/exchange.json"), "USD").unwrap();
    assert_eq!(er.date, "20.12.2026");
    let mut crypto = parse_crypto(include_bytes!("data/feeds/crypto.json"), &default_crypto_options()).unwrap();
    assert!(crypto.covers(&["BTC".into()], &["EUR".into()]));
    assert!(!crypto.covers(&["BTC".into()], &["GBP".into()]));
    let newer = parse_crypto(br#"{"bitcoin":{"gbp":75000}}"#, &default_crypto_options()).unwrap();
    crypto.merge(newer);
    assert!(crypto.covers(&["BTC".into()], &["eur".into(), "gbp".into()]));
    assert_eq!(crypto.prices["BTC"]["gbp"], 75000.0);
    assert_eq!(crypto.prices["BTC"]["eur"], 86000.0);
}
