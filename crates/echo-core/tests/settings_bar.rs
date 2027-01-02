use echo_core::settings::{
    bar::{self, normalize_bar_layout},
    import, parse, to_json, BarEntry, BarLayout,
};
use serde_json::{json, Value};

#[test]
fn go_v5_group_and_normalization_vectors() {
    let vectors: Value = serde_json::from_str(include_str!("data/settings/go_group_vectors.json")).unwrap();
    assert_eq!(vectors.as_array().unwrap().len(), 17);
    for vector in vectors.as_array().unwrap() {
        let layout: BarLayout = serde_json::from_value(json!({"version":4,"entries":vector["input"]})).unwrap();
        let expected: Vec<BarEntry> = serde_json::from_value(vector["expected"].clone()).unwrap();
        let actual = normalize_bar_layout(layout);
        assert_eq!(actual.entries, expected, "{}", vector["name"]);
        assert_eq!(actual.version, 5);
        assert_eq!(normalize_bar_layout(actual.clone()), actual, "{}", vector["name"]);
    }
}

// The original shared fixture predates v5. Compare its widget metadata and page
// markers; removed spacers are covered by exact v5 coordinate vectors above.
fn persisted_metadata(entries: &[BarEntry]) -> Value {
    Value::Array(
        entries
            .iter()
            .filter(|e| e.r#type != "spacer" || e.page)
            .map(|e| {
                let mut value = serde_json::to_value(e).unwrap();
                value.as_object_mut().unwrap().remove("at");
                value.as_object_mut().unwrap().remove("offset");
                value
            })
            .collect(),
    )
}

#[test]
fn original_go_shared_fixtures_import_with_v5_metadata() {
    let fixtures: Value = serde_json::from_str(include_str!("data/settings/bar_fixtures.json")).unwrap();
    let mut count = 0;
    for group in ["normalization", "migration_v3", "migration_v2"] {
        for fixture in fixtures[group].as_array().unwrap() {
            for (input_key, expected_key) in [
                ("input", "expected_entries"),
                ("input_small_leading", "expected_small_leading_entries"),
                ("input_large_leading", "expected_large_leading_entries"),
            ] {
                let Some(input) = fixture.get(input_key) else {
                    continue;
                };
                count += 1;
                let imported = import::parse(&json!({"bar_layout":input}).to_string());
                let layout = &imported.settings.bar_layout;
                assert_eq!(layout.version, 5);
                assert_eq!(layout.entries.iter().filter(|e| e.id == "echo").count(), 1);
                assert!(layout.entries.iter().all(|e| e.r#type != "spacer" || e.page));
                assert!(layout.entries.iter().filter(|e| e.page).count() <= 8);
                if let Some(expected) = fixture.get(expected_key) {
                    let expected: Vec<BarEntry> = serde_json::from_value(expected.clone()).unwrap();
                    assert_eq!(
                        persisted_metadata(&layout.entries),
                        persisted_metadata(&expected),
                        "{}",
                        fixture["name"]
                    );
                }
                if let Some(expected) = fixture.get("expected_entry_ids") {
                    let expected: Vec<_> = expected
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|v| v.as_str() != Some("spacer:flex"))
                        .cloned()
                        .collect();
                    let actual: Vec<_> = layout.entries.iter().map(|e| json!(e.id)).collect();
                    assert_eq!(actual, expected, "{}", fixture["name"]);
                }
                if let Some(expected) = fixture.get("expected_items") {
                    assert_eq!(serde_json::to_value(&layout.items).unwrap(), *expected, "{}", fixture["name"]);
                }
                assert_eq!(parse(&to_json(&imported.settings)).0, imported.settings);
            }
        }
    }
    assert_eq!(count, 22);
}

#[test]
fn go_v2_v3_anchors_and_offsets() {
    let v2 =
        import::parse(r#"{"bar_layout":{"version":2,"zones":{"left":["music"],"center":["echo"],"right":["clock"]}}}"#)
            .settings
            .bar_layout;
    assert_eq!(v2.entries.iter().map(|e| e.at).collect::<Vec<_>>(), [Some(0.0), Some(0.5), Some(1.0)]);
    let v3=import::parse(r#"{"bar_layout":{"version":3,"blocks":[{"id":"timer","slot":0,"span":1},{"id":"start","slot":3,"span":1},{"id":"echo","slot":14,"span":3}]}}"#).settings.bar_layout;
    assert_eq!(v3.entries[0].at, Some(0.0));
    assert_eq!(v3.entries[1].offset, 12);
    assert_eq!(v3.entries[2].at, Some(1.0));
    assert!(v3.blocks.is_empty() && v3.zones.is_none());
    assert_eq!(v3.slot_size, 0);
}

#[test]
fn go_length_dock_and_bar_mode_tables() {
    for (input, expected) in
        [(0.0, 1.0), (-1.0, 0.3), (0.1, 0.3), (0.4, 0.4), (2.0, 1.0), (f64::NAN, 1.0), (f64::INFINITY, 1.0)]
    {
        assert_eq!(bar::normalize_bar_length(input), expected);
    }
    for dock in ["top", "left", "right", "bottom", "future", ""] {
        let layout =
            import::parse(&json!({"bar_layout":{"version":5,"dock":dock,"keep_on_desktop":false}}).to_string())
                .settings
                .bar_layout;
        assert_eq!(layout.dock, if ["top", "left", "right"].contains(&dock) { dock } else { "bottom" });
        assert_eq!(layout.mode, "");
    }
    for keep in [true, false] {
        for version in [0, 1, 2, 3, 4, 5] {
            let text = json!({"bar_layout":{"version":version,"keep_on_desktop":keep}}).to_string();
            let layout = import::parse(&text).settings.bar_layout;
            assert_eq!(layout.mode, "");
            assert!(!layout.extra.contains_key("keep_on_desktop"));
        }
    }
    for (saved, mode) in [
        (json!({}), ""),
        (json!({"mode":"reserve","keep_on_desktop":true}), "reserve"),
        (json!({"mode":"autohide"}), "autohide"),
        (json!({"mode":"future"}), ""),
    ] {
        let layout = import::parse(&json!({"bar_layout":saved}).to_string()).settings.bar_layout;
        assert_eq!(layout.mode, mode);
    }
}

#[test]
fn go_widget_variants_and_grouping_sensitivity() {
    for id in [
        "cpu",
        "ram",
        "gpu",
        "network",
        "ping",
        "quota_claude",
        "quota_chatgpt",
        "quota_gemini",
        "recorder",
        "volume",
        "battery",
        "aliases",
        "quick_toggles",
        "wifi",
        "bluetooth",
        "windows_theme",
        "recycle_bin",
        "quick_settings",
        "clock",
        "weather",
        "speedtest",
        "music",
        "hardware",
        "timer",
    ] {
        for variant in bar::variants(id) {
            let layout = import::parse(
                &json!({"bar_layout":{"version":5,"entries":[{"id":id,"type":"widget","variant":variant}]}})
                    .to_string(),
            )
            .settings
            .bar_layout;
            assert_eq!(layout.entries[0].variant, *variant, "{id}");
        }
    }
    for (id, variant, joined) in [
        ("battery", "chip", true),
        ("battery", "details", false),
        ("volume", "icon", true),
        ("volume", "slider", false),
        ("weather", "chip", true),
        ("weather", "details", false),
        ("speedtest", "chip", true),
        ("speedtest", "details", false),
        ("clock", "digital", true),
        ("clock", "analog", false),
        ("aliases", "button", true),
        ("aliases", "row", false),
        ("quick_toggles", "full", true),
        ("hotspot", "", true),
        ("recorder", "chip", false),
    ] {
        let layout=import::parse(&json!({"bar_layout":{"version":5,"entries":[{"id":"cpu","type":"widget"},{"id":id,"type":"widget","variant":variant,"joined":true}]}}).to_string()).settings.bar_layout;
        assert_eq!(layout.entries[1].joined, joined, "{id}/{variant}");
    }
}

/// The widget is only offered: neither a new layout nor a saved one gets it by itself.
#[test]
fn the_speed_test_widget_comes_only_when_added() {
    let has = |l: &BarLayout| l.entries.iter().any(|e| e.id == "speedtest");
    assert!(!has(&BarLayout::default()));
    for version in 0..=5 {
        let saved = json!({"bar_layout":{"version":version,"entries":[
            {"id":"echo","type":"widget"},{"id":"network","type":"widget","variant":"percent"},
            {"id":"ping","type":"widget"},{"id":"hardware","type":"widget"}]}});
        assert!(!has(&import::parse(&saved.to_string()).settings.bar_layout), "version {version}");
    }
    let old = r#"{"bar_layout":{"version":5,"entries":[{"id":"network","type":"widget","variant":"percent"},{"id":"echo","type":"widget"}]}}"#;
    let layout = import::parse(old).settings.bar_layout;
    let ids: Vec<_> = layout.entries.iter().map(|e| (e.id.as_str(), e.variant.as_str())).collect();
    assert_eq!(ids, [("network", "percent"), ("echo", "")]);
}

#[test]
fn go_hidden_apps_removed_pins_and_apps_widget_migration() {
    let s=import::parse(r#"{"bar_layout":{"version":5,"entries":[{"id":"apps","type":"widget"},{"id":"echo","type":"widget"}],"items":{"pinned":{"removed":true},"app:hidden":{"hidden":true},"app:visible":{"icon":"fixture"},"orphan":{"custom":123}}}}"#).settings;
    assert_eq!(s.bar_layout.entries[0].id, "pinned");
    assert!(s.bar_layout.items.contains_key("pinned"));
    assert!(s.bar_layout.items.contains_key("app:hidden"));
    assert_eq!(s.bar_layout.items.len(), 2);
    assert_eq!(parse(&to_json(&s)).0, s);
}

#[test]
fn go_entry_and_page_limits_and_generated_id_reservations() {
    let entries: Vec<_> = (0..1100).map(|i| json!({"id":format!("app:{i}"),"type":"app"})).collect();
    let layout = import::parse(&json!({"bar_layout":{"version":5,"entries":entries}}).to_string()).settings.bar_layout;
    assert_eq!(layout.entries.len(), 1000);
    assert_eq!(layout.entries.last().unwrap().id, "echo");
    let entries: Vec<_> = (0..12).map(|i| json!({"id":format!("page:{i}"),"type":"spacer","page":true})).collect();
    let layout = import::parse(&json!({"bar_layout":{"version":5,"main_screen":100,"entries":entries}}).to_string())
        .settings
        .bar_layout;
    assert_eq!(layout.entries.iter().filter(|e| e.page).count(), 8);
    assert_eq!(layout.main_screen, 0);
    let layout=import::parse(r#"{"bar_layout":{"version":4,"entries":[{"id":"","type":"spacer","page":true},{"id":"sp-1","type":"spacer","page":true},{"id":"sp-1","type":"spacer","page":true},{"id":"echo"}]}}"#).settings.bar_layout;
    assert_eq!(layout.entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["sp-2", "sp-1", "sp-3", "echo"]);
}

#[test]
fn zero_anchor_and_main_screen_zero_survive_json() {
    let s=import::parse(r#"{"bar_layout":{"version":5,"main_screen":0,"entries":[{"id":"echo","at":0},{"id":"page","type":"spacer","page":true},{"id":"clock","at":0.5}]}}"#).settings;
    let encoded = to_json(&s);
    assert!(encoded.contains("\"at\": 0.0"));
    assert!(!encoded.contains("\"at\": -0"));
    assert!(!encoded.contains("\"offset\""));
    let again = parse(&encoded).0;
    assert_eq!(again, s);
    assert_eq!(again.bar_layout.main_screen, 0);
}

#[test]
fn a_saved_layout_with_the_dropped_map_widget_loads_without_it() {
    let entries = json!([{"id":"clock","type":"widget"},{"id":"map","type":"widget"}]);
    let layout: BarLayout = serde_json::from_value(json!({"version":5,"entries":entries})).unwrap();
    let ids: Vec<String> = normalize_bar_layout(layout).entries.into_iter().map(|e| e.id).collect();
    assert!(ids.contains(&"clock".to_string()) && !ids.contains(&"map".to_string()), "{ids:?}");
}

#[test]
fn gemini_has_no_two_rings_and_a_saved_one_becomes_a_ring() {
    let text = json!({"bar_layout":{"version":5,"entries":[{"id":"quota_gemini","type":"widget","variant":"rings"}]}});
    let layout = import::parse(&text.to_string()).settings.bar_layout;
    assert_eq!(layout.entries[0].variant, "ring");
}

#[test]
fn the_downloads_widget_comes_only_when_added() {
    let has = |l: &BarLayout| l.entries.iter().any(|e| e.id == "downloads");
    assert!(!has(&BarLayout::default()));
    let saved =
        r#"{"bar_layout":{"version":5,"entries":[{"id":"clock","type":"widget"},{"id":"echo","type":"widget"}]}}"#;
    assert!(!has(&import::parse(saved).settings.bar_layout));
}
