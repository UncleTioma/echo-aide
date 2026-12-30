use echo_core::settings::{parse, theme, to_json, Settings, Warning};
use serde_json::{json, Value};

fn invalid(warnings: &[Warning], path: &str) -> bool {
    warnings.iter().any(|warning| matches!(warning, Warning::InvalidField { path: found } if found == path))
}

#[test]
fn defaults_and_empty_object_agree() {
    let (settings, warnings) = parse("{}");
    assert!(warnings.is_empty());
    assert_eq!(settings, Settings::default());
    assert_eq!(settings.language, "en");
    assert_eq!(settings.input_device_id, -1);
    assert_eq!(settings.tts_voice, "en_US-kristin-medium");
    assert_eq!(settings.chat_history_limit, 50);
    assert_eq!(settings.bar_layout.version, 5);
    assert_eq!(settings.bar_layout.main_screen, 1);
    assert!(settings.follow_windows_theme);
    assert!(settings.stt_model_path.is_empty());
    assert!(settings.voice_dir.is_empty());
    assert!(!settings.spotlight_compact);
    assert_eq!(settings.weather_units, "celsius");
    assert_eq!(settings.currency_pairs, ["USD/UAH"]);
    assert_eq!(settings.crypto_coins, ["BTC", "ETH", "SOL"]);
    assert_eq!(serde_json::to_value(settings).unwrap().as_object().unwrap().len(), 93);
}

#[test]
fn every_field_recovers_from_wrong_type_without_erasing_other_fields() {
    let defaults = serde_json::to_value(Settings::default()).unwrap();
    for (field, default) in defaults.as_object().unwrap() {
        let wrong_type = if default.is_string() || default.is_array() { json!(false) } else { json!("bad type") };
        for wrong in [Value::Null, wrong_type] {
            // An optional field: null is "not chosen yet".
            if wrong == *default {
                continue;
            }
            let mut input = json!({"default_city":"Fixture City", "voice_enabled":false});
            input[field] = wrong;
            let (settings, warnings) = parse(&input.to_string());
            let actual = serde_json::to_value(settings).unwrap();
            assert_eq!(&actual[field], default, "field {field}");
            assert!(invalid(&warnings, field), "no diagnostic for {field}: {warnings:?}");
            assert!(!warnings.iter().any(Warning::requires_broken_backup));
            if field != "default_city" {
                assert_eq!(actual["default_city"], "Fixture City");
            }
            if field != "voice_enabled" {
                assert_eq!(actual["voice_enabled"], false);
            }
        }
    }
}

#[test]
fn the_old_default_update_address_becomes_the_default() {
    let old = r#"{"update_server_url":"https://old.example/echo/updates/latest.json"}"#;
    let (settings, warnings) = parse(old);
    assert!(warnings.is_empty());
    assert_eq!(settings, Settings::default());
    for typed in [
        "https://example.com/latest.json",
        "https://old.example/echo/updates/latest-test.json",
        "https://old.example/my/echo/updates/latest.json",
        "http://old.example/echo/updates/latest.json",
    ] {
        let (settings, _) = parse(&json!({ "update_server_url": typed }).to_string());
        assert_eq!(settings.update_server_url, typed, "typed by the user");
    }
}

#[test]
fn bad_document_requests_backup_and_never_exposes_input() {
    for input in ["", "{", "[]", "null", "false", "42", "{} trailing", "{\"gemini_api_key\":\"fixture-secret\","] {
        let (settings, warnings) = parse(input);
        assert_eq!(settings, Settings::default());
        assert_eq!(warnings, [Warning::BrokenDocument]);
        assert!(warnings[0].requires_broken_backup());
        assert!(!format!("{warnings:?}").contains("fixture-secret"));
    }
}

#[test]
fn unknown_fields_are_kept_and_explicit_false_survives() {
    let (settings, warnings) = parse(
        r#"{"future":{"nested":12},"open_chat_on_reply":false,"voice_enabled":false,"follow_windows_theme":false}"#,
    );
    assert!(warnings.is_empty());
    assert!(!settings.open_chat_on_reply);
    assert!(!settings.voice_enabled);
    assert!(!settings.follow_windows_theme);
    assert!(to_json(&settings).contains("\"nested\": 12"));
}

#[test]
fn semantic_invalid_values_fall_back_separately() {
    let (settings, warnings) = parse(
        r#"{"ai_provider":"future","theme":"future","chat_history_limit":35,"tts_speed":-1,"recorder_max_minutes":601,"recorder_keep_audio_days":-1,"default_city":"Fixture City","shell_mode":"bar","currency_quote":" eur ","news_language":"ua"}"#,
    );
    assert_eq!(settings.ai_provider, "gemini");
    assert_eq!(settings.theme, "dark");
    assert_eq!(settings.chat_history_limit, 50);
    assert_eq!(settings.tts_speed, 1.0);
    assert_eq!(settings.recorder_max_minutes, 240);
    assert_eq!(settings.recorder_keep_audio_days, 0);
    assert_eq!(settings.default_city, "Fixture City");
    assert_eq!(settings.shell_mode, "bar");
    assert_eq!(settings.currency_quote, "EUR");
    assert_eq!(settings.news_language, "uk");
    for field in
        ["ai_provider", "theme", "chat_history_limit", "tts_speed", "recorder_max_minutes", "recorder_keep_audio_days"]
    {
        assert!(invalid(&warnings, field));
    }
}

#[test]
fn nested_layout_fields_recover_independently() {
    let (settings, warnings) = parse(
        r#"{"bar_layout":{"dock":7,"length":"bad","align":"end","entries":[{"id":"clock","type":"widget","variant":false,"at":0,"offset":"bad"},{"id":"weather","type":"widget","variant":"details"},{"id":"echo","type":"widget","preset":"compact"}],"items":{"clock":{"zone":"UTC"}}}}"#,
    );
    let layout = &settings.bar_layout;
    assert_eq!(layout.dock, "bottom");
    assert_eq!(layout.length, 1.0);
    assert_eq!(layout.align, "end");
    assert_eq!(layout.entries[0].variant, "digital");
    assert_eq!(layout.entries[0].at, Some(0.0));
    assert_eq!(layout.entries[1].variant, "details");
    assert_eq!(layout.entries[2].preset, "compact");
    assert_eq!(layout.items["clock"]["zone"], "UTC");
    for path in
        ["bar_layout.dock", "bar_layout.length", "bar_layout.entries[0].variant", "bar_layout.entries[0].offset"]
    {
        assert!(invalid(&warnings, path));
    }
}

#[test]
fn round_trip_and_serde_have_same_recovery() {
    for input in ["{}", include_str!("data/settings/expected_all_fields.json"), r#"{"bar_layout":{"main_screen":0}}"#] {
        let (settings, _) = parse(input);
        let encoded = to_json(&settings);
        let (again, warnings) = parse(&encoded);
        assert_eq!(settings, again);
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(serde_json::from_str::<Settings>(input).unwrap(), settings);
        assert!(!encoded.contains('\r'));
    }
    let input = r#"{"theme":"unknown","recorder_max_minutes":"bad","default_city":"Fixture City"}"#;
    assert_eq!(serde_json::from_str::<Settings>(input).unwrap(), parse(input).0);
}

#[test]
fn invalid_caller_floats_are_serialized_with_field_defaults() {
    let settings = Settings { tts_speed: f64::NAN, ..Settings::default() };
    assert_eq!(parse(&to_json(&settings)).0.tts_speed, 1.0);
}

#[test]
fn integer_overflow_and_bad_list_elements_recover_without_losing_bar_siblings() {
    let (settings, warnings) = parse(
        r#"{"window_width":9223372036854775807,"enabled_home_widgets":["timer",false],"bar_layout":{"entries":[42,{"id":"echo","preset":"compact"},{"id":"clock","variant":"analog"}]}}"#,
    );
    assert_eq!(settings.window_width, 980);
    assert_eq!(settings.enabled_home_widgets, Settings::default().enabled_home_widgets);
    assert_eq!(settings.bar_layout.entries.len(), 2);
    assert_eq!(settings.bar_layout.entries[0].preset, "compact");
    assert_eq!(settings.bar_layout.entries[1].variant, "analog");
    for field in ["window_width", "enabled_home_widgets", "bar_layout.entries[0]"] {
        assert!(invalid(&warnings, field));
    }
}

#[test]
fn go_chat_history_reply_and_local_model_policy_tables() {
    for limit in [0, -5, 1, 35, 999, 10, 20, 50, 100, 200] {
        let (settings, _) = parse(&json!({"chat_history_limit":limit}).to_string());
        assert_eq!(settings.chat_history_limit, if [10, 20, 50, 100, 200].contains(&limit) { limit } else { 50 });
    }
    for (mode, max, want_mode, want_max) in
        [("future", -1, "short", 32), ("never", 42, "never", 42), ("always", 0, "always", 32)]
    {
        let (settings, _) =
            parse(&json!({"speak_replies":mode,"speak_short_max_chars":max,"open_chat_on_reply":false}).to_string());
        assert_eq!(settings.speak_replies, want_mode);
        assert_eq!(settings.speak_short_max_chars, want_max);
        assert!(!settings.open_chat_on_reply);
    }
    for enabled in [false, true] {
        for gpu in [false, true] {
            for cpu in [false, true] {
                let settings =
                    Settings { local_model_enabled: enabled, local_model_allow_cpu: cpu, ..Settings::default() };
                assert_eq!(settings.should_run_local_model(gpu), enabled && (gpu || cpu));
            }
        }
    }
}

#[test]
fn widget_settings_normalize_and_recover() {
    let (settings, warnings) = parse(
        r#"{"weather_units":" F ","currency_pairs":[" eur / uah ","EUR/UAH","USD/UAH"],"crypto_coins":[" eth ","BTC","eth"]}"#,
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    assert_eq!(settings.weather_units, "fahrenheit");
    assert_eq!(settings.currency_pairs, ["EUR/UAH", "USD/UAH"]);
    assert_eq!(settings.crypto_coins, ["ETH", "BTC"]);

    let (fallback, warnings) = parse(
        r#"{"weather_units":"kelvin","currency_pairs":["bad"],"crypto_coins":[]}"#,
    );
    assert_eq!(fallback.weather_units, "celsius");
    assert_eq!(fallback.currency_pairs, ["USD/UAH"]);
    assert_eq!(fallback.crypto_coins, ["BTC", "ETH", "SOL"]);
    for field in ["weather_units", "currency_pairs", "crypto_coins"] {
        assert!(invalid(&warnings, field), "missing warning for {field}");
    }
}

#[test]
fn go_theme_registry_without_environment_access() {
    assert_eq!(theme::available_themes(false).count(), 3);
    assert_eq!(theme::available_themes(true).count(), 4);
    assert_eq!(theme::theme_for_windows(false), "light");
    assert_eq!(theme::theme_for_windows(true), "dark");
    for info in theme::THEMES {
        assert_eq!(theme::theme_by_id(info.id), Some(&info));
        let (settings, _) = parse(&json!({"theme":format!(" {} ",info.id.to_uppercase())}).to_string());
        assert_eq!(settings.theme, info.id);
    }
}
