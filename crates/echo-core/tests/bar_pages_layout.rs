use echo_core::bar_pages::*;

fn m(capacity: f64) -> Metrics {
    Metrics { capacity, gap: 4.0, pad: 8.0 }
}

fn xs(p: &BarPages) -> Vec<(usize, usize, f64)> {
    p.items.iter().map(|i| (i.index, i.page, i.x)).collect()
}

#[test]
fn one_screen_is_one_unlimited_row_that_scrolls() {
    let widths = [100.0, 200.0, 300.0];
    let p = layout(&widths, m(300.0), 1, 0.0);
    // content = 600 + 2 gaps + 2 pads
    assert_eq!(p.content_width, 624.0);
    assert_eq!(p.max_scroll, 324.0);
    assert_eq!(xs(&p), vec![(0, 0, 8.0), (1, 0, 112.0), (2, 0, 316.0)]);
    assert!(p.items.iter().all(|i| !i.overflows));
    assert_eq!(p.pages, 1);
    assert!(!p.show_indicator());
}

#[test]
fn one_screen_scroll_is_clamped_and_nan_safe() {
    let widths = [100.0, 200.0, 300.0];
    assert_eq!(layout(&widths, m(300.0), 1, 1000.0).scroll, 324.0);
    assert_eq!(layout(&widths, m(300.0), 1, -5.0).scroll, 0.0);
    assert_eq!(layout(&widths, m(300.0), 1, f64::NAN).scroll, 0.0);
    assert_eq!(layout(&widths, m(300.0), 1, 100.0).scroll, 100.0);
}

#[test]
fn one_screen_that_fits_has_no_scroll() {
    let p = layout(&[100.0, 100.0], m(600.0), 1, 50.0);
    assert_eq!(p.max_scroll, 0.0);
    assert_eq!(p.scroll, 0.0);
}

#[test]
fn zero_screens_counts_as_one() {
    let widths = [100.0, 200.0, 300.0];
    assert_eq!(layout(&widths, m(300.0), 0, 40.0), layout(&widths, m(300.0), 1, 40.0));
}

#[test]
fn empty_bar_has_no_pages_and_no_indicator() {
    for screens in [1, 2, 4] {
        let p = layout(&[], m(300.0), screens, 0.0);
        assert!(p.items.is_empty());
        assert_eq!(p.pages, 0);
        assert!(!p.show_indicator());
        assert_eq!(p.content_width, 16.0);
    }
}

#[test]
fn grid_spills_to_the_next_screen_in_order() {
    let widths = [300.0, 250.0, 200.0, 150.0];
    let p = layout(&widths, m(350.0), 2, 99.0);
    assert_eq!(p.pages, 2);
    assert!(p.show_indicator());
    // Scroll is ignored with two or more screens.
    assert_eq!(p.scroll, 0.0);
    assert_eq!(p.max_scroll, 0.0);
    assert_eq!(xs(&p), vec![(0, 0, 8.0), (1, 1, 8.0), (2, 1, 262.0), (3, 1, 466.0)]);
    assert_eq!(p.page_items(1).count(), 3);
    // The last page takes the rest even though it sticks out.
    assert_eq!(p.items.iter().map(|i| i.overflows).collect::<Vec<_>>(), vec![false, false, true, true]);
}

#[test]
fn grid_that_fits_on_one_page_shows_no_indicator() {
    let p = layout(&[100.0, 100.0], m(600.0), 3, 0.0);
    assert_eq!(p.pages, 1);
    assert!(!p.show_indicator());
}

#[test]
fn grid_fills_each_page_before_starting_the_next() {
    let widths = [300.0, 300.0, 300.0];
    let p = layout(&widths, m(400.0), 2, 0.0);
    assert_eq!(p.pages, 2);
    assert_eq!(p.items.iter().map(|i| i.page).collect::<Vec<_>>(), vec![0, 1, 1]);
    // Overflow stays on the last page; nothing is dropped or pushed to a third screen.
    assert_eq!(p.items.len(), 3);
}

#[test]
fn grid_oversized_item_sits_alone_and_is_marked() {
    let widths = [200.0, 800.0, 200.0];
    let p = layout(&widths, m(600.0), 5, 0.0);
    assert_eq!(p.pages, 3);
    assert_eq!(xs(&p), vec![(0, 0, 8.0), (1, 1, 8.0), (2, 2, 8.0)]);
    assert_eq!(p.items.iter().map(|i| i.overflows).collect::<Vec<_>>(), vec![false, true, false]);
    assert!(p.show_indicator());
}

#[test]
fn page_items_yields_only_that_page() {
    let p = layout(&[300.0, 250.0, 200.0, 150.0], m(350.0), 2, 0.0);
    let page0: Vec<usize> = p.page_items(0).map(|i| i.index).collect();
    let page1: Vec<usize> = p.page_items(1).map(|i| i.index).collect();
    assert_eq!(page0, vec![0]);
    assert_eq!(page1, vec![1, 2, 3]);
}
