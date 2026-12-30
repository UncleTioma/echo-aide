use echo_core::keys::*;

fn chord(mods: u8, key: u16) -> Trigger {
    Trigger::Chord(Chord { mods, key })
}

#[test]
fn parses_table() {
    let cases: &[(&str, Trigger)] = &[
        ("off", Trigger::Off),
        ("OFF", Trigger::Off),
        ("WinTap", Trigger::WinTap),
        ("win tap", Trigger::WinTap),
        ("Win+S", chord(MOD_WIN, 0x53)),
        ("win + s", chord(MOD_WIN, 0x53)),
        ("Alt+Space", chord(MOD_ALT, VK_SPACE)),
        ("Ctrl+Space", chord(MOD_CTRL, VK_SPACE)),
        ("Ctrl+Alt+K", chord(MOD_CTRL | MOD_ALT, 0x4B)),
        ("K+Alt+Ctrl", chord(MOD_CTRL | MOD_ALT, 0x4B)),
        ("Control+Shift+F12", chord(MOD_CTRL | MOD_SHIFT, 0x7B)),
        ("Super+1", chord(MOD_WIN, 0x31)),
        ("F9", chord(0, 0x78)),
        ("Ctrl+Esc", chord(MOD_CTRL, VK_ESCAPE)),
    ];
    for (s, want) in cases {
        assert_eq!(Trigger::parse(s).as_ref(), Ok(want), "{s}");
    }
}

#[test]
fn rejects_bad_input() {
    assert_eq!(Trigger::parse(""), Err(ParseError::Empty));
    assert_eq!(Trigger::parse("  "), Err(ParseError::Empty));
    assert_eq!(Trigger::parse("Ctrl+Alt"), Err(ParseError::MissingKey));
    assert_eq!(Trigger::parse("Ctrl+A+B"), Err(ParseError::MultipleKeys));
    assert_eq!(Trigger::parse("Ctrl+Ctrl+A"), Err(ParseError::DuplicateModifier("Ctrl".into())));
    assert_eq!(Trigger::parse("Ctrl+Banana"), Err(ParseError::UnknownKey("Banana".into())));
    assert_eq!(Trigger::parse("Ctrl++A"), Err(ParseError::UnknownKey(String::new())));
    assert_eq!(Trigger::parse("S"), Err(ParseError::NeedsModifier));
    assert_eq!(Trigger::parse("Ctrl+F25"), Err(ParseError::UnknownKey("F25".into())));
    assert!(Trigger::parse("Win+WinTap").is_err());
}

#[test]
fn display_round_trips() {
    for s in ["off", "WinTap", "Win+S", "Ctrl+Alt+K", "Alt+Space", "Ctrl+Shift+F5", "F9", "Win+Left"] {
        let t = Trigger::parse(s).unwrap();
        assert_eq!(t.to_string(), s);
        assert_eq!(Trigger::parse(&t.to_string()), Ok(t));
    }
}

#[test]
fn error_messages_are_readable() {
    assert!(ParseError::UnknownKey("x".into()).to_string().contains("x"));
}
