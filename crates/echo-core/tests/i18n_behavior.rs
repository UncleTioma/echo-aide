use echo_core::i18n::{language, language_from_locale, set_language, tr, tr_args, trn, validate, Language};

const UK: &str = include_str!("../i18n/uk.txt");

#[test]
fn language_behavior_and_concurrent_switching() {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            set_language(Language::En);
        }
    }
    let _reset = Reset;
    assert_eq!(language(), Language::En);
    assert_eq!(tr("Open settings"), "Open settings");
    assert_eq!(tr("Missing key"), "Missing key");
    assert_eq!(tr_args("Hello, {name}", &[("name", "Olena")]), "Hello, Olena");
    assert_eq!(tr_args("{unknown} {name} {name} {", &[("name", "{unknown}")]), "{unknown} {unknown} {unknown} {");
    for n in [0, 1, 2, 4, 5, 11, 12, 14, 21, 22, 25, 101, 111, u64::MAX] {
        assert_eq!(trn(n, "{n} file", "{n} files"), format!("{n} {}", if n == 1 { "file" } else { "files" }));
    }

    for n in [0, 1, 2, 5, 11, 21, 22, 25, 101, 111] {
        assert_eq!(
            trn(n, "{n} day until New Year", "{n} days until New Year"),
            format!("{n} {} until New Year", if n == 1 { "day" } else { "days" })
        );
        for (one, other) in [("day", "days"), ("hour", "hours"), ("minute", "minutes")] {
            assert_eq!(trn(n, one, other), if n == 1 { one } else { other });
        }
    }
    set_language(Language::Uk);
    for (n, day, hour, minute) in [
        (0, "днів", "годин", "хвилин"),
        (1, "день", "година", "хвилина"),
        (2, "дні", "години", "хвилини"),
        (4, "дні", "години", "хвилини"),
        (5, "днів", "годин", "хвилин"),
        (11, "днів", "годин", "хвилин"),
        (12, "днів", "годин", "хвилин"),
        (14, "днів", "годин", "хвилин"),
        (21, "день", "година", "хвилина"),
        (22, "дні", "години", "хвилини"),
        (25, "днів", "годин", "хвилин"),
        (101, "день", "година", "хвилина"),
        (111, "днів", "годин", "хвилин"),
    ] {
        assert_eq!(trn(n, "{n} day until New Year", "{n} days until New Year"), format!("До Нового року: {n} {day}"));
        for (one, other, expected) in [("day", "days", day), ("hour", "hours", hour), ("minute", "minutes", minute)] {
            assert_eq!(trn(n, one, other), expected);
        }
    }
    assert_eq!(language(), Language::Uk);
    assert_eq!(tr("Open settings"), "Відкрити налаштування");
    assert_eq!(tr("Missing key"), "Missing key");
    assert_eq!(tr_args("Hello, {name}", &[("name", "Olena")]), "Привіт, Olena");
    assert_eq!(tr_args("Hello, {name}", &[]), "Привіт, {name}");
    assert_eq!(tr_args("{unknown} {name}", &[("name", "Олена")]), "{unknown} Олена");
    for (n, expected) in [
        (0, "0 файлів"),
        (1, "1 файл"),
        (2, "2 файли"),
        (4, "4 файли"),
        (5, "5 файлів"),
        (11, "11 файлів"),
        (12, "12 файлів"),
        (14, "14 файлів"),
        (21, "21 файл"),
        (22, "22 файли"),
        (25, "25 файлів"),
        (101, "101 файл"),
        (111, "111 файлів"),
        (u64::MAX, "18446744073709551615 файлів"),
    ] {
        assert_eq!(trn(n, "{n} file", "{n} files"), expected);
    }
    assert_eq!(trn(1, "{n} item", "{n} items"), "1 item");
    assert_eq!(trn(2, "{n} item", "{n} items"), "2 items");
    assert_eq!(trn(2, "Settings", "settings"), "settings");

    let threads: Vec<_> = (0..8)
        .map(|id| {
            std::thread::spawn(move || {
                for index in 0..500 {
                    set_language(if (id + index) % 2 == 0 { Language::En } else { Language::Uk });
                    assert!(matches!(tr("Settings"), "Settings" | "Налаштування"));
                    assert!(matches!(
                        tr_args("Hello, {name}", &[("name", "Olena")]).as_str(),
                        "Hello, Olena" | "Привіт, Olena"
                    ));
                    assert!(matches!(trn(22, "{n} file", "{n} files").as_str(), "22 files" | "22 файли"));
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    set_language(Language::En);
    assert_eq!(language(), Language::En);
}

#[test]
fn catalogue_validation() {
    assert!(validate(UK).is_empty());
    assert!(validate("# comment\r\n\r\nkey\tvalue\r\na\\n\\t\tb\\n\\t").is_empty());
    let errors = validate("# comment\nmissing tab\n\tvalue\nkey\tfirst\nkey\tsecond\na\\n\tx\na\\n\ty");
    assert_eq!(errors.len(), 4);
    for (error, line) in errors.iter().zip([2, 3, 5, 7]) {
        assert!(error.contains(&format!("line {line}:")), "{error}");
    }
    assert!(errors[0].contains("TAB"));
    assert!(errors[1].contains("empty key"));
    assert!(errors[2].contains("duplicate key"));
}

#[test]
fn locale_detection() {
    for locale in ["uk", "uk-UA", "UK-ua", "Uk", "uk_US", "ukrainian"] {
        assert_eq!(language_from_locale(locale), Language::Uk, "{locale}");
    }
    for locale in ["", "u", "en", "en-US", "ru-UA", "en-UK", " українська", "🦀", "українська"] {
        assert_eq!(language_from_locale(locale), Language::En, "{locale}");
    }
}
