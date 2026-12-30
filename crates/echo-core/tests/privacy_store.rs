use echo_core::privacy::{store, Engine, Entity, ModelError};
use std::path::PathBuf;

fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("echo-privacy-store-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir
}

#[test]
fn manual_words_and_cross_request_mapping_survive_a_reload() {
    let dir = temp("words");
    let mut calls = 0;
    let mut nothing = |_: &str| -> Result<Vec<Entity>, ModelError> {
        calls += 1;
        Ok(Vec::new())
    };
    let mut engine = Engine::from_state(store::load(&dir).unwrap());
    let first = engine.prepare("Проєкт Секрет", &["Секрет".into()], Some(&mut nothing)).unwrap();
    assert_eq!(first.text, "Проєкт [ІНШЕ_1]");
    store::save(&dir, engine.local_state()).unwrap();

    // The cached text is the masked one (the user's words are listed beside it, as before).
    let cache = store::load(&dir).unwrap().cache.unwrap();
    assert!(!cache.text.contains("Секрет"));

    let mut engine = Engine::from_state(store::load(&dir).unwrap());
    let next = engine.apply("Секрет: b@example.com", &[], Some(&mut nothing)).unwrap();
    assert_eq!(next.text, "[ІНШЕ_1]: [EMAIL_1]");
    assert_eq!(engine.restore(&next.text), "Секрет: b@example.com");
    // The same transcript and words come from the cache, without the model.
    let before = calls;
    engine.prepare("Проєкт Секрет", &["Секрет".into()], Some(&mut |_: &str| panic!("cached"))).unwrap();
    assert_eq!(calls, before);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_damaged_map_is_an_error_and_a_cached_warning_is_retried() {
    let dir = temp("damaged");
    let mut failing = |_: &str| -> Result<Vec<Entity>, ModelError> { Err(ModelError::Truncated) };
    let mut engine = Engine::default();
    let first = engine.prepare("Олена прийшла", &[], Some(&mut failing)).unwrap();
    assert!(!first.warning.is_empty());
    store::save(&dir, engine.local_state()).unwrap();
    let mut engine = Engine::from_state(store::load(&dir).unwrap());
    let mut found = |_: &str| Ok(vec![Entity::new("Олена", "PERSON")]);
    let second = engine.prepare("Олена прийшла", &[], Some(&mut found)).unwrap();
    assert!(second.warning.is_empty() && !second.text.contains("Олена"));
    std::fs::write(dir.join("privacy").join("map.json"), "{broken").unwrap();
    assert!(store::load(&dir).is_err());
    let _ = std::fs::remove_dir_all(dir);
}
