//! Ported from the TS `BarScreenFit.test.ts` helper cases (screenFit.ts).

use echo_core::bar_pages::*;

fn m(capacity: f64) -> Metrics {
    Metrics { capacity, gap: 4.0, pad: 8.0 }
}

#[test]
fn used_width_counts_gaps_and_both_pads() {
    assert_eq!(used_width(&[], 4.0, 8.0), 16.0);
    assert_eq!(used_width(&[100.0], 4.0, 8.0), 116.0);
    assert_eq!(used_width(&[100.0, 200.0], 4.0, 8.0), 320.0);
}

#[test]
fn fits_allows_one_dip_of_tolerance() {
    assert!(fits(&[], m(15.0)));
    assert!(!fits(&[], m(14.0)));
    assert!(fits(&[100.0, 200.0], m(320.0)));
    assert!(fits(&[100.0, 200.0], m(319.0)));
    assert!(!fits(&[100.0, 200.0], m(318.0)));
}

#[test]
fn pick_screen_prefers_current_then_next_then_wraps_then_adds() {
    let screens = vec![vec![500.0], vec![500.0], vec![200.0]];
    let mm = m(600.0);
    assert_eq!(pick_screen_for(50.0, 0, &screens, mm, 9), Some(0));
    assert_eq!(pick_screen_for(100.0, 0, &screens, mm, 9), Some(2));
    assert_eq!(pick_screen_for(100.0, 1, &screens, mm, 9), Some(2));

    let wrap = vec![vec![200.0], vec![550.0], vec![550.0]];
    assert_eq!(pick_screen_for(100.0, 1, &wrap, mm, 9), Some(0));

    let full = vec![vec![550.0], vec![550.0]];
    assert_eq!(pick_screen_for(100.0, 0, &full, mm, 9), Some(2));
    assert_eq!(pick_screen_for(100.0, 0, &full, mm, 2), None);
}

#[test]
fn pick_screen_with_no_screens_creates_the_first_one() {
    assert_eq!(pick_screen_for(10.0, 0, &[], m(600.0), 3), Some(0));
    assert_eq!(pick_screen_for(10.0, 0, &[], m(600.0), 0), None);
}

#[test]
fn split_into_pages_fills_in_order_isolates_oversized_and_respects_max() {
    assert!(split_into_pages(&[], m(600.0), 5).is_empty());

    let normal = [300.0, 250.0, 200.0, 150.0];
    assert_eq!(split_into_pages(&normal, m(600.0), 5), vec![vec![0, 1], vec![2, 3]]);

    let oversized = [200.0, 800.0, 200.0];
    assert_eq!(split_into_pages(&oversized, m(600.0), 5), vec![vec![0], vec![1], vec![2]]);

    assert_eq!(split_into_pages(&normal, m(350.0), 2), vec![vec![0], vec![1, 2, 3]]);
}

#[test]
fn page_stops_add_steps_inside_wide_screens_clamp_and_merge_within_one_unit() {
    let span = |left: f64, width: f64| Span { left, width };
    let stop = |stop: f64, screen: usize| Stop { stop, screen };

    assert_eq!(page_stops(&[span(0.0, 600.0), span(600.0, 600.0)], 600.0, 600.0), vec![stop(0.0, 0), stop(600.0, 1)]);

    assert_eq!(
        page_stops(&[span(0.0, 1500.0), span(1500.0, 600.0)], 600.0, 1500.0),
        vec![stop(0.0, 0), stop(600.0, 0), stop(900.0, 0), stop(1500.0, 1)]
    );

    assert_eq!(
        page_stops(&[span(0.0, 1200.0), span(1200.0, 600.0)], 600.0, 900.0),
        vec![stop(0.0, 0), stop(600.0, 0), stop(900.0, 1)]
    );

    assert_eq!(page_stops(&[span(0.0, 601.0), span(601.0, 600.0)], 600.0, 601.0), vec![stop(0.0, 0), stop(601.0, 1)]);

    assert_eq!(
        page_stops(&[span(0.0, 600.0), span(600.0, 600.0), span(1200.0, 600.0)], 600.0, 600.0),
        vec![stop(0.0, 0), stop(600.0, 1)]
    );
}
