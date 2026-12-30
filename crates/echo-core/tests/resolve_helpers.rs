use echo_core::resolve::*;
#[test]
fn registry_rejects_invalid_patterns_and_identifiers() {
    for json in [
        r#"{"sites":[{"id":""}]}"#,
        r#"{"sites":[{"id":"A"},{"id":"a"}]}"#,
        r#"{"commands":[{"id":""}]}"#,
        r#"{"commands":[{"id":"a"},{"id":"a"}]}"#,
        r#"{"commands":[{"id":"a","patterns":["{unknown}"]}]}"#,
    ] {
        assert!(RegistryData::from_json(json).is_err(), "{json}");
    }
    for pattern in ["", "(a", "a)", "((a))", "{city", "city}", "(a|)", "x|y", "{text} x", "{number??}"] {
        assert!(compile_pattern(pattern).is_err(), "{pattern}");
    }
}
#[test]
fn duration_and_host_boundaries() {
    for (s, expected) in [
        ("00:01", Some("1m")),
        ("99:59", Some("99h59m")),
        ("00:00", None),
        ("01:60", None),
        ("0m", None),
        ("півтори години", Some("90m")),
        ("1,5 години", Some("1.5h")),
        ("1h 30m", Some("1h30m")),
    ] {
        assert_eq!(parse_duration_tokens(&s.split_whitespace().collect::<Vec<_>>()).as_deref(), expected, "{s}");
    }
    for host in ["localhost", "DESKTOP-123", "a.b", "8.8.8.8", "a-b.example"] {
        assert!(is_valid_host(host), "{host}");
    }
    for host in ["", "256.1.1.1", "1.2", "a..b", "a--b", "-a", "a-", "a.123", "a_b", "::1"] {
        assert!(!is_valid_host(host), "{host}");
    }
    let pattern = compile_pattern("(connect to|rdp) {host} {port?}").unwrap();
    assert_eq!(
        pattern.match_text("connect to Server 65535").unwrap(),
        Args::from([("host".into(), "server".into()), ("port".into(), "65535".into())])
    );
    assert!(pattern.match_text("rdp server 65536").is_none());
}
#[test]
fn math_functions_and_parser_boundaries() {
    for (input, value) in [
        ("2^3^2", 512.0),
        ("-2^2", 4.0),
        ("cbrt(27)", 3.0),
        ("cos(0)", 1.0),
        ("tan(0)", 0.0),
        ("ln(e)", 1.0),
        ("exp(0)", 1.0),
        ("pow(2,3)", 8.0),
        ("round(-1.5)", -2.0),
        ("floor(1.9)", 1.0),
        ("ceil(1.1)", 2.0),
        ("min(3,2,1)", 1.0),
        ("max(1,2,3)", 3.0),
    ] {
        assert!((evaluate_calc(input).unwrap().2 - value).abs() < 1e-9, "{input}");
    }
    for input in ["sqrt(-1)", "pow(1)", "min()", "sin(1,2)", "2..3+1", "2 3", "2+", "(2+3", "1e3", "2**3"] {
        assert!(evaluate_calc(input).is_none(), "{input}");
    }
    assert!(evaluate_calc(&format!("{}2+2{}", "(".repeat(300), ")".repeat(300))).is_none());
}
#[test]
fn catalog_preparation_and_language_helpers() {
    let apps = vec![CatalogApp { slug: "steam".into(), name: "Steam".into(), aliases: vec![] }];
    let prepared = Catalog::new(1, apps.clone(), vec![]);
    let mut automatic = Catalog::default();
    automatic.apps = apps;
    assert_eq!(
        resolve("стім", Some(&prepared), &Options::default()),
        resolve("стім", Some(&automatic), &Options::default())
    );
    assert_eq!(normalize_lang(" UK "), "uk");
    assert_eq!(normalize_lang("de"), "en");
    assert_eq!(strip_launch_verb(" OPEN Word "), "Word");
    assert_eq!(phonetic_key("Word"), phonetic_key("ворд"));
    assert_ne!(phonetic_key("private"), phonetic_key("привіт"));
    assert_eq!(phonetic_key("VII"), "vii");
    assert!(is_date_word("ЗАВТРА"));
    assert!(!is_date_word("yesterday"));
}

/// The upstream 500-app benchmark, runnable without a benchmark dependency.
#[test]
#[ignore = "manual performance measurement"]
fn benchmark_resolve_500_apps() {
    let apps = (0..500)
        .map(|i| CatalogApp {
            slug: format!("app-slug-{i:03}"),
            name: format!("Sample Application {i:03}"),
            aliases: vec![format!("програма-{i:03}")],
        })
        .collect();
    let flows =
        (0..10).map(|i| CatalogFlow { alias: format!("flow-{i}"), name: format!("Робочий сценарій {i}") }).collect();
    let cat = Catalog::new(0, apps, flows);
    let opt = Options::default();
    let queries =
        ["app-slug-250", "відкрий sample application 123", "sample", "загугли щось цікаве", "що таке квантова фізика"];
    let start = std::time::Instant::now();
    for i in 0..1000 {
        std::hint::black_box(resolve(queries[i % queries.len()], Some(&cat), &opt));
    }
    eprintln!("500 apps: {:?}/query over 1000 queries", start.elapsed() / 1000);
}

#[test]
fn url_encoding_and_file_rejection() {
    let r = resolve("open HTTPS://Example.com/тест?q=Київ", None, &Options::default());
    assert_eq!(r.best.kind, Kind::Url);
    assert_eq!(r.best.id, "https://Example.com/%D1%82%D0%B5%D1%81%D1%82?q=Київ");
    for q in ["example.com/%zz", "user@example.com", "main.go", "example.com?q=test"] {
        assert!(resolve(q, None, &Options::default()).items.iter().all(|c| c.kind != Kind::Url), "{q}");
    }
}
