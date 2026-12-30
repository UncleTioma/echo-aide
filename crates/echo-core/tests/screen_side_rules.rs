use echo_core::screen_side::*;

fn base() -> SideInput {
    SideInput {
        window: WindowKind::Normal,
        auto_hide: AutoHide::Off,
        window_touches_bar: false,
        revealed: false,
        open: false,
        urgent: false,
    }
}

#[test]
fn shows_everything_when_nothing_special() {
    assert_eq!(screen_side(&base()), Side::Full);
}

#[test]
fn maximised_normal_window_is_not_fullscreen() {
    for w in [WindowKind::None, WindowKind::Normal, WindowKind::Maximised] {
        assert_eq!(screen_side(&SideInput { window: w, ..base() }), Side::Full, "{w:?}");
    }
}

#[test]
fn fullscreen_hides_everything() {
    let i = SideInput { window: WindowKind::Fullscreen, ..base() };
    assert_eq!(screen_side(&i), Side::Nothing);
}

#[test]
fn fullscreen_urgent_pill_gets_through() {
    let i = SideInput { window: WindowKind::Fullscreen, urgent: true, ..base() };
    assert_eq!(screen_side(&i), Side::PillOnly);
}

#[test]
fn fullscreen_open_panel_wins_over_urgent_pill() {
    let i = SideInput { window: WindowKind::Fullscreen, open: true, ..base() };
    assert_eq!(screen_side(&i), Side::PanelOnly);
    assert_eq!(screen_side(&SideInput { urgent: true, ..i }), Side::PanelOnly);
}

#[test]
fn fullscreen_ignores_edge_reveal() {
    let i = SideInput { window: WindowKind::Fullscreen, revealed: true, auto_hide: AutoHide::Always, ..base() };
    assert_eq!(screen_side(&i), Side::Nothing);
}

#[test]
fn auto_hide_always() {
    let i = SideInput { auto_hide: AutoHide::Always, ..base() };
    assert_eq!(screen_side(&i), Side::Nothing);
    assert_eq!(screen_side(&SideInput { revealed: true, ..i }), Side::Full);
    assert_eq!(screen_side(&SideInput { urgent: true, ..i }), Side::PillOnly);
    assert_eq!(screen_side(&SideInput { open: true, ..i }), Side::PanelOnly);
    assert_eq!(screen_side(&SideInput { open: true, revealed: true, ..i }), Side::Full);
}

#[test]
fn auto_hide_when_window_touches() {
    let i = SideInput { auto_hide: AutoHide::WhenWindowTouches, ..base() };
    assert_eq!(screen_side(&i), Side::Full, "no window on the bar: stays");
    let t = SideInput { window_touches_bar: true, ..i };
    assert_eq!(screen_side(&t), Side::Nothing);
    assert_eq!(screen_side(&SideInput { revealed: true, ..t }), Side::Full);
    assert_eq!(screen_side(&SideInput { urgent: true, ..t }), Side::PillOnly);
}

#[test]
fn auto_hide_off_ignores_touching_and_reveal() {
    let i = SideInput { window_touches_bar: true, ..base() };
    assert_eq!(screen_side(&i), Side::Full);
}

#[test]
fn classify_table() {
    let mon = Rect::new(-1920, -200, 0, 880);
    let work = Rect::new(-1920, -200, 0, 840);
    let cases = [
        // (rect, zoomed, caption, shell, qruns, expected)
        (mon, false, false, false, 0, WindowKind::Fullscreen), // F11 video / borderless game
        (mon, true, true, false, 0, WindowKind::Maximised),    // maximised with auto-hide taskbar
        (work, true, true, false, 0, WindowKind::Maximised),
        (Rect::new(-1500, 0, -500, 500), false, true, false, 0, WindowKind::Normal),
        (Rect::new(-1500, 0, -500, 500), false, false, false, 3, WindowKind::Fullscreen), // exclusive D3D
        (Rect::new(-1500, 0, -500, 500), false, true, false, 4, WindowKind::Fullscreen),  // presentation
        (mon, false, false, true, 0, WindowKind::None),                                   // desktop / taskbar
        (Rect::default(), false, false, false, 0, WindowKind::None),
        (Rect::new(0, 0, 1920, 1080), false, false, false, 0, WindowKind::None), // other monitor
    ];
    for (r, z, c, s, q, want) in cases {
        assert_eq!(classify_window(r, mon, z, c, s, q), want, "{r:?} z={z} c={c} s={s} q={q}");
    }
}

#[test]
fn window_touches_strip_rules() {
    let strip = Rect::new(-1912, 1040, -8, 1080);
    assert!(window_touches_strip(Rect::new(-1900, 1000, -900, 1050), strip));
    assert!(!window_touches_strip(Rect::new(-1912, 0, -8, 1040), strip), "ends exactly at the strip");
    assert!(!window_touches_strip(Rect::default(), strip));
}
