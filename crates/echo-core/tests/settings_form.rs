use echo_core::keys::{ParseError, MOD_ALT, MOD_CTRL};
use echo_core::settings::Settings;
use echo_core::settings_form::{
    capture_hotkey, choices, format_bytes, hotkeys_conflict, rows, search, set_offline_mode, set_value, toggle_field,
    value, Capture, Context, Id, Kind, Row, Section,
};

fn all() -> Vec<Row> {
    rows(&Settings::default(), &Context::default())
}

#[test]
fn five_sections_match_old_echo() {
    assert_eq!(Section::ALL.len(), 5);
    for section in Section::ALL {
        assert!(all().iter().any(|r| r.section == section), "{section:?}");
        assert_eq!(Section::from_id(section.id()), Some(section));
    }
    assert_eq!(Section::from_id("recorder"), Some(Section::Dictaphone));
    assert_eq!(Section::from_id("dictaphone"), Some(Section::Dictaphone));
    assert_eq!(Section::from_id("widgets"), None);
}

#[test]
fn the_bar_mode_row_is_there_only_with_a_bar() {
    let has = |s: &Settings| rows(s, &Context::default()).iter().any(|r| r.id == Id::BarMode);
    let mut s = Settings::default();
    assert!(!has(&s));
    for mode in ["assistant_bar", "bar"] {
        s.shell_mode = mode.into();
        assert!(has(&s), "{mode}");
    }
    assert_eq!(value(Id::BarMode, &s), "reserve");
    set_value(Id::BarMode, &mut s, "autohide");
    assert_eq!((s.bar_layout.mode.as_str(), value(Id::BarMode, &s).as_str()), ("autohide", "autohide"));
    assert_eq!(choices(Id::BarMode, &s, &Context::default()).len(), 2);
}

#[test]
fn search_matches_words_across_label_hint_and_section() {
    let found = search(&all(), "record audio");
    assert!(found.iter().any(|r| r.id == Id::SystemAudio));
    assert!(found.iter().all(|r| r.section == Section::Dictaphone));
    assert!(search(&all(), "zzz").is_empty());
    assert_eq!(search(&all(), "").len(), all().len());
}

#[test]
fn every_select_shows_its_current_value() {
    let s = Settings::default();
    let cx = Context::default();
    for row in all().iter().filter(|r| matches!(r.kind, Kind::Select | Kind::SearchSelect | Kind::Segmented)) {
        let options = choices(row.id, &s, &cx);
        assert!(options.iter().any(|(v, _)| *v == value(row.id, &s)), "{:?}", row.id);
    }
}

#[test]
fn toggles_and_clamping_work() {
    let mut s = Settings::default();
    for row in all().iter().filter(|r| r.kind == Kind::Toggle && r.id != Id::Autostart) {
        assert!(toggle_field(row.id, &mut s).is_some(), "{:?}", row.id);
    }
    set_offline_mode(&mut s, false);
    assert!(!s.local_model_enabled && !s.enable_offline_fallback);
    set_value(Id::MaxMinutes, &mut s, "2");
    assert_eq!(s.recorder_max_minutes, 5);
    set_value(Id::MaxMinutes, &mut s, "999");
    assert_eq!(s.recorder_max_minutes, 600);
    set_value(Id::ShortChars, &mut s, "0");
    assert_eq!(s.speak_short_max_chars, 1);
    set_value(Id::TtsSpeed, &mut s, "1.1500001");
    assert_eq!(s.tts_speed, 1.15);
}

#[test]
fn hotkey_capture_and_conflict() {
    assert_eq!(capture_hotkey(0x11, MOD_CTRL), Capture::Wait);
    assert_eq!(capture_hotkey(0x1B, 0), Capture::Cancel);
    assert_eq!(capture_hotkey(0x20, MOD_ALT), Capture::Set("Alt+Space".into()));
    assert_eq!(capture_hotkey(0x08, 0), Capture::Set("off".into()));
    assert_eq!(capture_hotkey(0x41, 0), Capture::Rejected(ParseError::NeedsModifier));
    assert_eq!(capture_hotkey(0x71, 0), Capture::Set("F2".into()));
    assert!(hotkeys_conflict("Ctrl+Space", "control + space"));
    assert!(!hotkeys_conflict("Ctrl+Space", "Alt+Space"));
    assert!(!hotkeys_conflict("off", "off"));
}

#[test]
fn a_part_of_disk_usage_never_reads_larger_than_the_total() {
    let (models, recordings, chats) = (5_315_022_080_u64, 717_414, 70_758);
    let total = models + recordings + chats;
    for (uk, part, sum) in [(false, "4.95 GB", "4.95 GB"), (true, "4,95 ГБ", "4,95 ГБ")] {
        assert_eq!(format_bytes(models, uk), part);
        assert_eq!(format_bytes(total, uk), sum);
    }
    assert_eq!(format_bytes(recordings, false), "700.6 KB");
    assert_eq!(format_bytes(chats, false), "69.1 KB");
    // A download line does not change width on whole gigabytes.
    assert_eq!(format_bytes(1024_u64.pow(3), false), "1.00 GB");
}

#[test]
fn format_bytes_matches_en_and_uk() {
    assert_eq!(format_bytes(0, false), "0 B");
    assert_eq!(format_bytes(31_539, false), "30.8 KB");
    assert_eq!(format_bytes(5_315_022_080, false), "4.95 GB");
    assert_eq!(format_bytes(31_539, true), "30,8 КБ");
}
