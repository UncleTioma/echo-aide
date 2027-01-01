use echo_core::settings::{
    import::{self, ImportContext},
    parse, to_json, Settings, Warning,
};
use serde_json::{json, Value};

#[test]
fn all_79_go_fields_are_accounted_for() {
    let input = include_str!("data/settings/go_all_fields.json");
    let expected: Value = serde_json::from_str(include_str!("data/settings/expected_all_fields.json")).unwrap();
    assert_eq!(serde_json::from_str::<Value>(input).unwrap().as_object().unwrap().len(), 79);
    let imported = import::parse(input);
    let actual = serde_json::to_value(&imported.settings).unwrap();
    // Rust settings: Spotlight placement, microphone id, airplane memory, widget extras, pill volume, Claude Code model,
    // the anonymize switch of the recordings, clipboard history (5), shelf (1), the wanted speech download and the explanation of the ChatGPT plan.
    // Hub layout, rate selections, player choice and the explicit map location are Rust-only settings; Go imports keep their defaults.
    assert_eq!(actual.as_object().unwrap().len(), 99);
    assert_eq!(actual["hub_name"], "");
    assert_eq!(actual["hub_player"], json!(Settings::default().hub_player));
    assert_eq!(actual["hub_cards_8a"], json!(Settings::default().hub_cards_8a));
    assert_eq!(actual["spotlight_compact"], false);
    assert_eq!(actual["weather_units"], "celsius");
    assert_eq!(actual["currency_pairs"], json!(["EUR/GBP"]));
    assert_eq!(actual["crypto_coins"], json!(["ETH"]));
    for (field, value) in expected.as_object().unwrap() {
        assert_eq!(&actual[field], value, "Go field {field}");
    }
    assert_eq!(imported.secrets.gemini_api_key, "fixture-gemini_api_key");
    assert_eq!(imported.secrets.openai_api_key, "fixture-openai_api_key");
    assert_eq!(imported.secrets.claude_api_key, "fixture-claude_api_key");
    assert_eq!(parse(&to_json(&imported.settings)).0, imported.settings);
}

#[test]
fn each_go_field_imports_on_its_own() {
    let input: Value = serde_json::from_str(include_str!("data/settings/go_all_fields.json")).unwrap();
    let expected: Value = serde_json::from_str(include_str!("data/settings/expected_all_fields.json")).unwrap();
    for (field, value) in input.as_object().unwrap() {
        let imported = import::parse(&json!({field:value}).to_string());
        if field.ends_with("_api_key") {
            let actual = match field.as_str() {
                "gemini_api_key" => imported.secrets.gemini_api_key,
                "openai_api_key" => imported.secrets.openai_api_key,
                "claude_api_key" => imported.secrets.claude_api_key,
                _ => unreachable!(),
            };
            assert_eq!(&Value::String(actual), value);
        } else {
            let actual = serde_json::to_value(imported.settings).unwrap();
            assert_eq!(actual[field], expected[field], "Go field {field}");
        }
    }
}

#[test]
fn credentials_are_separate_redacted_and_never_reencoded() {
    let input = r#"{"gemini_api_key":"fixture-sensitive-g","openai_api_key":"fixture-sensitive-o","claude_api_key":"fixture-sensitive-c","bar_layout":{"entries":[{"id":"echo","type":"widget"},{"id":"password","type":"widget"}],"items":{"echo":{"nested":{"access_token":"fixture-sensitive-t","label":"Keep"}},"password":{"length":24}}}}"#;
    let imported = import::parse(input);
    assert_eq!(imported.secrets.additional["bar_layout.items.echo.nested.access_token"], "fixture-sensitive-t");
    assert_eq!(imported.settings.bar_layout.items["password"]["length"], 24);
    assert_eq!(imported.settings.bar_layout.items["echo"]["nested"]["label"], "Keep");
    for encoded in [
        to_json(&imported.settings),
        serde_json::to_string(&imported.settings).unwrap(),
        format!("{imported:?}"),
        format!("{:?}", parse(input)),
    ] {
        assert!(!encoded.contains("fixture-sensitive"), "secret leaked");
    }
    let direct = serde_json::from_str::<Settings>(input).unwrap();
    assert!(!serde_json::to_string(&direct).unwrap().contains("fixture-sensitive"));
    let layout: echo_core::settings::BarLayout = serde_json::from_value(json!({
        "items":{"password":{"length":24,"api_key":"fixture-sensitive-extra"}}
    }))
    .unwrap();
    assert_eq!(layout.items["password"]["length"], 24);
    assert!(!serde_json::to_string(&layout).unwrap().contains("fixture-sensitive"));
    assert_eq!(imported.warnings.iter().filter(|w| matches!(w, Warning::SecretRemoved { .. })).count(), 4);
}

#[test]
fn malformed_secret_does_not_discard_good_settings() {
    let imported = import::parse(r#"{"gemini_api_key":123,"voice_enabled":false,"openai_api_key":"fixture-only"}"#);
    assert!(imported.secrets.gemini_api_key.is_empty());
    assert_eq!(imported.secrets.openai_api_key, "fixture-only");
    assert!(!imported.settings.voice_enabled);
    assert!(imported.warnings.contains(&Warning::InvalidField { path: "gemini_api_key".into() }));
}

#[test]
fn broken_import_requests_backup_and_has_no_partial_secrets() {
    for input in ["{", "[]", "null", r#"{"gemini_api_key":"fixture-only",}"#] {
        let imported = import::parse(input);
        assert_eq!(imported.settings, Settings::default());
        assert_eq!(imported.warnings, [Warning::BrokenDocument]);
        assert!(imported.secrets.gemini_api_key.is_empty());
    }
}

#[test]
fn go_local_model_aliases_and_current_name_precedence() {
    for (raw, enabled, cpu) in [
        (r#"{}"#, true, false),
        (r#"{"fast_router_enabled":true}"#, true, false),
        (r#"{"fast_router_enabled":false}"#, false, false),
        (r#"{"fast_router_enabled":true,"fast_router_allow_cpu":false}"#, true, false),
        (r#"{"fast_router_enabled":true,"fast_router_allow_cpu":true}"#, true, true),
        (
            r#"{"fast_router_enabled":false,"local_model_enabled":true,"fast_router_allow_cpu":true,"local_model_allow_cpu":false}"#,
            true,
            false,
        ),
    ] {
        let imported = import::parse(raw);
        assert_eq!(imported.settings.local_model_enabled, enabled);
        assert_eq!(imported.settings.local_model_allow_cpu, cpu);
        assert!(!to_json(&imported.settings).contains("fast_router_"));
    }
}

#[test]
fn go_recorder_clamping_fixed_settings_and_voice_rename() {
    for (raw, max, days) in [
        (r#"{}"#, 240, 0),
        (
            r#"{"recorder_system_audio":false,"recorder_live":false,"recorder_max_minutes":9999,"recorder_keep_audio_days":-3}"#,
            600,
            0,
        ),
        (r#"{"recorder_max_minutes":1,"recorder_keep_audio_days":9999}"#, 5, 3650),
    ] {
        let imported = import::parse(raw);
        assert_eq!(imported.settings.recorder_max_minutes, max);
        assert_eq!(imported.settings.recorder_keep_audio_days, days);
    }
    let imported = import::parse(
        r#"{"tts_voice":"en_US-amy-medium","remember_window_size":false,"privacy_restore_names":false,"recorder_call_prompt":true,"recorder_call_prompt_browsers":true,"window_scale":"150%","simple_answers_local":true}"#,
    );
    let s = imported.settings;
    assert_eq!(s.tts_voice, "en_US-kristin-medium");
    assert!(s.remember_window_size && s.privacy_restore_names);
    assert!(!s.recorder_call_prompt && !s.recorder_call_prompt_browsers && !s.simple_answers_local);
    assert_eq!(s.window_scale, "100%");
}

#[test]
fn go_follow_windows_theme_migration_uses_explicit_context() {
    for (raw, windows_dark, want_follow, want_theme) in [
        (r#"{"theme":"dark"}"#, Some(true), true, "dark"),
        (r#"{"theme":"light"}"#, Some(false), true, "light"),
        (r#"{"theme":"light"}"#, Some(true), false, "light"),
        (r#"{"theme":"midnight"}"#, Some(true), false, "midnight"),
        (r#"{"theme":"dark"}"#, None, false, "dark"),
        (r#"{"theme":"midnight","follow_windows_theme":true}"#, None, true, "midnight"),
        (r#"{"theme":"dark","follow_windows_theme":false}"#, Some(true), false, "dark"),
    ] {
        let s = import::with_context(raw, ImportContext { windows_dark, experimental_themes: false }).settings;
        assert_eq!(s.follow_windows_theme, want_follow);
        assert_eq!(s.theme, want_theme);
    }
    assert_eq!(import::parse(r#"{"theme":"glass"}"#).settings.theme, "dark");
    assert_eq!(
        import::with_context(
            r#"{"theme":"glass"}"#,
            ImportContext { experimental_themes: true, windows_dark: Some(true) }
        )
        .settings
        .theme,
        "glass"
    );
}

#[test]
fn go_widget_fields_import_and_seed_lists() {
    let raw = r#"{
        "default_city":"Lviv",
        "currency_provider":"any",
        "currency_base":"eur",
        "currency_quote":"pln",
        "crypto_coin":"sol",
        "crypto_quote":"eur",
        "project_roots":"D:\\Projects, C:\\Code",
        "preferred_ide":"cursor"
    }"#;
    let s = import::parse(raw).settings;
    assert_eq!(s.default_city, "Lviv");
    assert_eq!(s.weather_units, "celsius");
    assert_eq!(s.currency_provider, "any");
    assert_eq!(s.currency_base, "EUR");
    assert_eq!(s.currency_quote, "PLN");
    assert_eq!(s.currency_pairs, ["EUR/PLN"]);
    assert_eq!(s.crypto_coin, "SOL");
    assert_eq!(s.crypto_quote, "EUR");
    assert_eq!(s.crypto_coins, ["SOL"]);
    assert_eq!(s.project_roots, r"D:\Projects, C:\Code");
    assert_eq!(s.preferred_ide, "cursor");
}
