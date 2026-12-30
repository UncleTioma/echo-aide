use echo_core::privacy::*;
use std::cell::Cell;

fn empty(_: &str) -> Result<Vec<Entity>, ModelError> {
    Ok(Vec::new())
}

#[test]
fn regex_types_go_corpus() {
    let cases: Vec<(String, String, String, bool)> =
        serde_json::from_str(include_str!("data/privacy/regex-cases.json")).unwrap();
    for (name, text, kind, want) in cases {
        assert_eq!(regex_entities(&text).iter().any(|e| e.kind == kind), want, "{name}: {text}");
    }
    let entities = regex_entities("a@example.com UA123456789012345678901234567 4111 1111 1111 1111 0501234567");
    assert_eq!(entities.iter().map(|e| e.kind.as_str()).collect::<Vec<_>>(), ["EMAIL", "IBAN", "CARD", "PHONE"]);
    assert!(!luhn("zzzz zzzz zzzz zzzz"));
}

#[test]
fn stable_map_inflections_restore_and_cache() {
    let mut calls = 0;
    let mut engine = Engine::default();
    let text = "Петренко написав Петренкові та ПЕТРЕНКА: a@example.com";
    let mut detect = |_: &str| {
        calls += 1;
        Ok(vec![Entity::new("Петренко", "PERSON"), Entity::new("Вигаданий", "PERSON")])
    };
    let result = engine.prepare(text, &[], Some(&mut detect)).unwrap();
    assert_eq!(result.text.matches("[ОСОБА_1]").count(), 3);
    assert_eq!(result.map.len(), 2);
    assert_eq!(result.restore("Вітаю [ОСОБА_1]!"), "Вітаю Петренко!");
    assert_eq!(result.apply("Петренка і a@example.com"), "[ОСОБА_1] і [EMAIL_1]");
    let cached = engine.prepare(text, &[], Some(&mut detect)).unwrap();
    assert_eq!(cached.text, result.text);
    engine.prepare(&format!("{text}!"), &[], Some(&mut detect)).unwrap();
    assert_eq!(calls, 2);
    let cache = serde_json::to_string(&engine.local_state().cache).unwrap();
    for original in ["a@example.com", "Петренко"] {
        assert!(!cache.contains(original));
        assert!(!serde_json::to_string(&result).unwrap().contains(original));
    }
    let state = serde_json::from_slice(&serde_json::to_vec(engine.local_state()).unwrap()).unwrap();
    let reopened = Engine::from_state(state);
    assert_eq!(reopened.restore("[EMAIL_1]"), "a@example.com");
}

#[test]
fn manual_words_and_cross_request_mapping() {
    let mut engine = Engine::default();
    let result = engine.prepare("Проєкт Секрет", &["Секрет".into()], Some(&mut empty)).unwrap();
    assert_eq!(result.text, "Проєкт [ІНШЕ_1]");
    let out = engine.apply("Секрет: b@example.com", &[], Some(&mut empty)).unwrap();
    assert_eq!(out.text, "[ІНШЕ_1]: [EMAIL_1]");
    assert_eq!(engine.restore(&out.text), "Секрет: b@example.com");
    let result = engine.prepare("Проєкт Секрет", &["Секрет".into(), "Проєкт".into()], Some(&mut empty)).unwrap();
    assert!(!result.text.contains("Проєкт"));
}

#[test]
fn fallback_and_cancellation() {
    let mut engine = Engine::default();
    let result = engine.prepare("Петренко: a@example.com", &[], None).unwrap();
    assert!(result.warning.starts_with(MODEL_UNAVAILABLE_WARNING));
    assert!(result.text.contains("[EMAIL_1]"));
    let mut detect = |_: &str| Err(ModelError::InvalidJson);
    let result = engine.prepare("Петренко: a@example.com", &[], Some(&mut detect)).unwrap();
    assert!(result.warning.starts_with(MODEL_UNAVAILABLE_WARNING));
    assert!(result.text.contains("[EMAIL_1]"));
    let before = engine.local_state().clone();
    assert_eq!(engine.prepare_with_cancel("text", &[], None, &|| true), Err(ModelError::Cancelled));
    assert_eq!(engine.local_state(), &before);
    let mut cancelled = |_: &str| Err(ModelError::Cancelled);
    assert_eq!(engine.prepare("b@example.com", &[], Some(&mut cancelled)), Err(ModelError::Cancelled));
    assert_eq!(engine.local_state(), &before);
    let cancellation = Cell::new(false);
    let mut detect = |_: &str| {
        cancellation.set(true);
        Ok(vec![])
    };
    assert_eq!(
        engine.prepare_with_cancel("new@example.com", &[], Some(&mut detect), &|| cancellation.get()),
        Err(ModelError::Cancelled)
    );
    assert_eq!(engine.local_state(), &before);
}

#[test]
fn boundaries_and_consistent_names() {
    let mut map = ReplacementMap::new();
    add_entity(&mut map, &Entity::new("Петренко", "PERSON"));
    add_entity(&mut map, &Entity::new("Петренка", "PERSON"));
    assert_eq!(map.len(), 1);
    assert_eq!(replace("НеПетренко та Петренкові; Петренко_тест", &map), "НеПетренко та [ОСОБА_1]; Петренко_тест");
    let full_name = ReplacementMap::from([("[ОСОБА_1]".into(), "Микола Петренко".into())]);
    assert_eq!(replace("Лист Миколі Петренкові", &full_name), "Лист [ОСОБА_1]");
    assert!(!contains_entity("fooexample@example.combar", "example@example.com"));
}

#[test]
fn chunks_bounded_on_reply_boundaries() {
    let text = format!("{}\n{}\n{}", "я".repeat(700), "б".repeat(900), "в".repeat(1500));
    let parts = chunks(&text, 1200);
    assert_eq!(parts.concat(), text);
    assert_eq!(parts[0], format!("{}\n", "я".repeat(700)));
    assert!(parts.iter().all(|p| p.chars().count() <= 1200));
    assert!(chunks("", 1200).is_empty());
    assert!(chunks("text", 0).is_empty());
    assert_eq!(chunks("\n\nЇ🙂", 1).concat(), "\n\nЇ🙂");
}

#[test]
fn cloud_provider_go_cases() {
    for provider in ["ollama", "lmstudio", "local", "LOCAL"] {
        assert!(!cloud_provider(provider));
    }
    for provider in ["openai", "claude", "gemini", ""] {
        assert!(cloud_provider(provider));
    }
}

#[test]
fn warnings_preserve_reasons() {
    for reason in [
        "Ollama не запущено",
        "LM Studio не запущено",
        "вбудована модель не запущена",
        "порт 11435 зайнятий іншою програмою",
        "локальна модель відповіла HTTP 401",
        "локальна модель повернула не JSON",
    ] {
        let mut detect = |_: &str| Err(ModelError::Unavailable(reason.into()));
        let result = Engine::default().prepare("Петро", &[], Some(&mut detect)).unwrap();
        assert_eq!(result.warning, format!("{MODEL_UNAVAILABLE_WARNING}{reason}"));
    }
}

#[test]
fn prepare_does_not_reuse_cached_warning() {
    let mut engine = Engine::default();
    let mut detect = |_: &str| Err(ModelError::Unavailable("модель недоступна".into()));
    let first = engine.prepare("Олена прийшла", &[], Some(&mut detect)).unwrap();
    assert!(!first.warning.is_empty());
    let mut detect = |_: &str| Ok(vec![Entity::new("Олена", "PERSON")]);
    let second = engine.prepare("Олена прийшла", &[], Some(&mut detect)).unwrap();
    assert!(second.warning.is_empty());
    assert!(!second.text.contains("Олена"));
}

#[test]
fn proper_noun_rules_catch_names_the_model_missed() {
    let text = include_str!("data/privacy/proper-nouns.txt");
    let mut detect =
        |_: &str| Ok(vec![Entity::new("1928", "ID"), Entity::new("людях", "OTHER"), Entity::new("Олено", "PERSON")]);
    let result = Engine::default().prepare(text, &[], Some(&mut detect)).unwrap();
    assert!(result.warning.is_empty());
    for leaked in ["Олександром", "Фемінгом", "Лондоні", "Флен", "Флемінг", "Флорд", "Чейн"]
    {
        assert!(!result.text.contains(leaked), "{leaked}: {}", result.text);
    }
    for kept in ["Повернувшись", "Вам", "ТЗ", "1945", "премію"] {
        assert!(result.text.contains(kept), "{kept}: {}", result.text);
    }
    assert_eq!(result.restore(&result.text), text);
}

#[test]
fn model_failure_still_applies_rules() {
    let mut detect = |_: &str| Err(ModelError::Truncated);
    let result = Engine::default().prepare("Вчора зустрів Олександра Петренка.", &[], Some(&mut detect)).unwrap();
    assert!(result.warning.starts_with(MODEL_UNAVAILABLE_WARNING));
    assert!(!result.text.contains("Петренка"));
}

#[test]
fn model_entity_filter() {
    let chunk = "Олександром Фемінгом у 1928 році, телефон 0501234567; патолог і біохімік.";
    for (text, kind, want) in [
        ("Олександр Фемінг", "PERSON", true),
        ("0501234567", "PHONE", true),
        ("1928", "ID", false),
        ("біохімік", "OTHER", false),
        ("Біохімік", "PERSON", false),
        ("Олено", "PERSON", false),
    ] {
        assert_eq!(accept_model_entity(chunk, &Entity::new(text, kind)), want, "{text}");
    }
}

#[test]
fn manual_add_remove_and_preview_diff() {
    let mut engine = Engine::default();
    engine.add_word("  Секрет  ");
    engine.add_word("СЕКРЕТ");
    engine.add_word(" ");
    let original = "Проєкт Секрет: a@example.com";
    let result = engine.prepare(original, &[], Some(&mut empty)).unwrap();
    assert_eq!(engine.local_state().manual_words, ["Секрет"]);
    let preview = result.preview(original);
    assert_eq!(preview.text, result.text);
    assert_eq!(preview.spans.len(), 2);
    let mut reconstructed = String::new();
    let mut pos = 0;
    for span in &preview.spans {
        assert_eq!(&original[span.start..span.end], span.original);
        reconstructed.push_str(&original[pos..span.start]);
        reconstructed.push_str(&span.replacement);
        pos = span.end;
    }
    reconstructed.push_str(&original[pos..]);
    assert_eq!(reconstructed, result.text);
    engine.remove_word("секрет");
    let result = engine.prepare(original, &[], Some(&mut empty)).unwrap();
    assert!(result.text.contains("Секрет"));
    assert!(result.text.contains("[EMAIL_1]"));
    engine.add_word("Секрет");
    assert!(!engine.prepare(original, &[], Some(&mut empty)).unwrap().text.contains("Секрет"));
}

#[test]
fn overlaps_choose_longest_and_restore_is_single_pass() {
    let map =
        ReplacementMap::from([("[ОСОБА_1]".into(), "Микола Петренко".into()), ("[ІНШЕ_1]".into(), "Микола".into())]);
    let preview = preview("Лист Миколі Петренкові", &map, "warning");
    assert_eq!(preview.text, "Лист [ОСОБА_1]");
    assert_eq!(preview.warning, "warning");
    assert_eq!(preview.spans.len(), 1);
    let map = ReplacementMap::from([
        ("[ІНШЕ_1]".into(), "[EMAIL_1]".into()),
        ("[EMAIL_1]".into(), "secret@example.com".into()),
    ]);
    assert_eq!(restore("[ІНШЕ_1] [EMAIL_1] [UNKNOWN_1]", &map), "[EMAIL_1] secret@example.com [UNKNOWN_1]");
}

#[test]
fn sha256_cache_fingerprints_match_go() {
    let cases = [
        ("", "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"),
        ("abc", "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"),
        (
            "abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq",
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1",
        ),
    ];
    for (text, hash) in cases {
        assert_eq!(Engine::default().prepare(text, &[], Some(&mut empty)).unwrap().hash, hash);
    }
}

#[test]
fn successful_earlier_chunks_survive_a_later_failure() {
    let text = format!("Олена прийшла. {}\nПетро пішов. a@example.com", "слово ".repeat(200));
    let mut calls = 0;
    let mut detect = |_: &str| {
        calls += 1;
        if calls == 1 {
            Ok(vec![Entity::new("Олена", "PERSON")])
        } else {
            Err(ModelError::InvalidJson)
        }
    };
    let result = Engine::default().prepare(&text, &[], Some(&mut detect)).unwrap();
    assert_eq!(calls, 2);
    assert!(!result.text.contains("Олена"));
    assert!(result.text.contains("[EMAIL_1]"));
    assert!(!result.warning.is_empty());
}

#[test]
fn question_discovery_updates_cached_transcript_masking() {
    let mut engine = Engine::default();
    let text = "Олена прийшла";
    let first = engine.prepare(text, &[], Some(&mut empty)).unwrap();
    assert_eq!(first.text, text);
    let mut detect = |_: &str| Ok(vec![Entity::new("Олена", "PERSON")]);
    engine.apply("Олена?", &[], Some(&mut detect)).unwrap();
    let next = engine.prepare(text, &[], Some(&mut empty)).unwrap();
    assert!(!next.text.contains("Олена"));
}

#[test]
fn removed_words_do_not_reassign_old_answer_identifiers() {
    let mut engine = Engine::default();
    engine.add_word("secret");
    let first = engine.prepare("secret", &[], Some(&mut empty)).unwrap();
    assert_eq!(first.text, "[ІНШЕ_1]");
    engine.remove_word("secret");
    engine.add_word("different");
    let next = engine.prepare("secret different", &[], Some(&mut empty)).unwrap();
    assert_eq!(next.text, "secret [ІНШЕ_2]");
    assert_eq!(engine.restore("[ІНШЕ_1] [ІНШЕ_2]"), "secret different");
}

#[test]
fn cached_transcript_without_its_mapping_is_rediscovered() {
    let mut engine = Engine::default();
    engine.prepare("a@example.com", &[], Some(&mut empty)).unwrap();
    let mut state = engine.into_local_state();
    state.map.clear();
    let result = Engine::from_state(state).prepare("a@example.com", &[], Some(&mut empty)).unwrap();
    assert_eq!(result.text, "[EMAIL_1]");
}
