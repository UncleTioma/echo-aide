use echo_core::screen_side::*;

fn spec(dock: Dock, pct: u32, align: Align) -> StripSpec {
    StripSpec { dock, length_pct: pct, align, thickness_dip: 48, dpi: 96 }
}

const MON: Rect = Rect::new(0, 0, 1920, 1040); // work area, taskbar excluded

#[test]
fn full_length_bottom_has_8_dip_margins() {
    assert_eq!(bar_strip(MON, spec(Dock::Bottom, 100, Align::Center)), Rect::new(8, 992, 1912, 1040));
}

#[test]
fn four_edges_full_length() {
    let m = Rect::new(0, 0, 1920, 1080);
    assert_eq!(bar_strip(m, spec(Dock::Top, 100, Align::Start)), Rect::new(8, 0, 1912, 48));
    assert_eq!(bar_strip(m, spec(Dock::Left, 100, Align::Start)), Rect::new(0, 8, 48, 1072));
    assert_eq!(bar_strip(m, spec(Dock::Right, 100, Align::Start)), Rect::new(1872, 8, 1920, 1072));
}

#[test]
fn alignment_on_bottom_half_length() {
    // available = 1920 - 16 = 1904; half = 952
    assert_eq!(bar_strip(MON, spec(Dock::Bottom, 50, Align::Start)), Rect::new(8, 992, 960, 1040));
    assert_eq!(bar_strip(MON, spec(Dock::Bottom, 50, Align::Center)), Rect::new(484, 992, 1436, 1040));
    assert_eq!(bar_strip(MON, spec(Dock::Bottom, 50, Align::End)), Rect::new(960, 992, 1912, 1040));
}

#[test]
fn alignment_on_vertical_docks() {
    let m = Rect::new(0, 0, 1920, 1080); // avail 1064; 50 % = 532
    assert_eq!(bar_strip(m, spec(Dock::Left, 50, Align::Start)), Rect::new(0, 8, 48, 540));
    assert_eq!(bar_strip(m, spec(Dock::Left, 50, Align::End)), Rect::new(0, 540, 48, 1072));
    assert_eq!(bar_strip(m, spec(Dock::Right, 50, Align::Center)), Rect::new(1872, 274, 1920, 806));
}

#[test]
fn length_is_clamped() {
    let lo = bar_strip(MON, spec(Dock::Bottom, 5, Align::Start));
    let at30 = bar_strip(MON, spec(Dock::Bottom, 30, Align::Start));
    assert_eq!(lo, at30);
    assert_eq!(
        bar_strip(MON, spec(Dock::Bottom, 400, Align::Start)),
        bar_strip(MON, spec(Dock::Bottom, 100, Align::Start))
    );
    assert_eq!(at30.width(), 571); // round(1904 * .3)
}

#[test]
fn negative_monitor_origin() {
    let m = Rect::new(-1920, -200, 0, 840);
    assert_eq!(bar_strip(m, spec(Dock::Bottom, 100, Align::Center)), Rect::new(-1912, 792, -8, 840));
    assert_eq!(bar_strip(m, spec(Dock::Top, 50, Align::Start)), Rect::new(-1912, -200, -960, -152));
    assert_eq!(bar_strip(m, spec(Dock::Left, 100, Align::Start)), Rect::new(-1920, -192, -1872, 832));
    assert_eq!(bar_strip(m, spec(Dock::Right, 100, Align::Start)), Rect::new(-48, -192, 0, 832));
}

#[test]
fn scale_150_percent() {
    let m = Rect::new(-2880, 0, 0, 1620);
    let s = StripSpec { dpi: 144, ..spec(Dock::Bottom, 100, Align::Center) };
    // margin 12, thickness 72
    assert_eq!(bar_strip(m, s), Rect::new(-2868, 1548, -12, 1620));
    let s = StripSpec { dpi: 144, ..spec(Dock::Left, 75, Align::End) };
    // avail 1620-24 = 1596; 75 % = 1197; removed 399
    assert_eq!(bar_strip(m, s), Rect::new(-2880, 12 + 399, -2880 + 72, 12 + 399 + 1197));
}

#[test]
fn dpi_zero_means_96() {
    let a = bar_strip(MON, StripSpec { dpi: 0, ..spec(Dock::Bottom, 100, Align::Start) });
    assert_eq!(a, bar_strip(MON, spec(Dock::Bottom, 100, Align::Start)));
}

#[test]
fn strip_always_inside_area() {
    for area in [MON, Rect::new(-1920, -200, 0, 840), Rect::new(1920, 0, 3840, 1080)] {
        for dock in [Dock::Bottom, Dock::Top, Dock::Left, Dock::Right] {
            for pct in [30, 33, 50, 75, 99, 100] {
                for align in [Align::Start, Align::Center, Align::End] {
                    for dpi in [96, 120, 144, 192] {
                        let r = bar_strip(area, StripSpec { dock, length_pct: pct, align, thickness_dip: 48, dpi });
                        assert!(area.covers(&r) && !r.is_empty(), "{area:?} {dock:?} {pct} {align:?} {dpi}: {r:?}");
                    }
                }
            }
        }
    }
}

#[test]
fn snapping() {
    let cases = [
        (50.0, 50),
        (47.0, 50),
        (53.0, 50),
        (53.5, 54),
        (46.0, 46),
        (73.0, 75),
        (77.9, 75),
        (78.5, 79),
        (97.0, 100),
        (96.0, 96),
        (120.0, 100),
        (10.0, 30),
        (29.6, 30),
        (f64::NAN, 100),
        (f64::INFINITY, 100),
    ];
    for (input, want) in cases {
        assert_eq!(snap_length(input), want, "{input}");
    }
}
