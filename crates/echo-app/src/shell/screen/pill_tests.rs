//! The text hotkey with the pill out of view. Needs the hidden desktop: the bar is a real window.

use super::*;
use crate::shell::{pill_reach, pill_window::PillWindow};
use echo_core::settings::{BarEntry, BarLayout};

struct Rig {
    gfx: Gfx,
    theme: Theme,
    data: BarData,
    screens: Vec<Screen>,
    pill: PillWindow,
    dir: std::path::PathBuf,
}

impl std::ops::Drop for Rig {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn widget(id: &str) -> BarEntry {
    BarEntry { id: id.into(), r#type: "widget".into(), at: Some(0.5), ..Default::default() }
}

fn page_break(n: usize) -> BarEntry {
    BarEntry { id: format!("sp-{n}"), r#type: "spacer".into(), page: true, ..Default::default() }
}

/// A drawn bar with `entries`; `None` outside the hidden desktop.
fn rig(name: &str, entries: Vec<BarEntry>) -> Option<Rig> {
    if std::env::var_os("ECHO_TEST").is_none() {
        eprintln!("skipped: needs the hidden desktop and ECHO_TEST=1");
        return None;
    }
    let dir = std::env::temp_dir().join(format!("echo-pill-reach-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let gfx = Gfx::new().expect("gfx");
    let monitor = echo_platform::monitors::enumerate().into_iter().find(|m| m.primary).expect("monitor");
    let data = BarData {
        layout: BarLayout { entries, length: 0.5, ..BarLayout::default() },
        ..crate::shell::render::sample_data()
    };
    let theme = Theme::dark();
    let config = BarConfig::new(&data.layout, true, |_| None);
    let mut screen = Screen::new(&gfx, monitor, &config, &theme).expect("screen");
    screen.sync_visibility(Raise::default(), None, 0);
    let pill = PillWindow::new(&dir).unwrap();
    let mut rig = Rig { gfx, theme, data, screens: vec![screen], pill, dir };
    rig.draw();
    Some(rig)
}

impl Rig {
    fn draw(&mut self) {
        let mut cx = Context { gfx: &self.gfx, theme: &self.theme, data: &mut self.data };
        self.screens[0].arrange();
        self.screens[0].paint(&mut cx, IslandKind::Bar).expect("paint");
    }

    fn press(&mut self) -> std::result::Result<(), &'static str> {
        let mut cx = Context { gfx: &self.gfx, theme: &self.theme, data: &mut self.data };
        pill_reach::toggle(Some(&mut self.pill), &mut self.screens, &mut cx)
    }

    fn at(&self) -> (usize, f64) {
        (self.screens[0].page, self.screens[0].scroll)
    }
}

#[test]
fn the_hotkey_turns_to_the_pill_on_any_screen_and_a_second_press_stays() {
    for (home, from) in [(0, 2), (2, 0), (1, 0)] {
        let ids = ["clock", "clock", "clock"].iter().enumerate().map(|(i, id)| if i == home { "echo" } else { id });
        let mut entries = Vec::new();
        for (i, id) in ids.enumerate() {
            if i > 0 {
                entries.push(page_break(i));
            }
            entries.push(widget(id));
        }
        let Some(mut rig) = rig("screens", entries) else { return };
        rig.screens[0].show_page(from);
        rig.draw();
        assert!(rig.screens[0].pill_anchor().is_none(), "what the hotkey used to look at");
        assert!(rig.screens[0].pill_away(&rig.data));

        assert_eq!(rig.press(), Ok(()));
        assert_eq!(rig.at().0, home);
        assert!(rig.pill.input_open() && rig.screens[0].slide.is_none());
        assert!(rig.screens[0].pill_anchor().is_some() && !rig.screens[0].pill_away(&rig.data));

        // Turned away while the field is open: the press closes it and leaves the bar alone.
        rig.screens[0].show_page(from);
        rig.draw();
        assert_eq!(rig.press(), Ok(()));
        assert!(!rig.pill.input_open());
        assert_eq!(rig.at().0, from);
    }
}

#[test]
fn running_buttons_push_the_pill_to_the_next_screen_and_it_is_found_there() {
    let mut entries = vec![widget("pinned"), widget("echo"), page_break(1), widget("clock")];
    entries[1].at = None;
    let Some(mut rig) = rig("spill", entries) else { return };
    assert!(rig.screens[0].pill_anchor().is_some());
    let app = rig.data.apps[0].clone();
    // A few more than one screen holds.
    let room = rig.screens[0].pill_spot(&rig.data).unwrap().room;
    let count = (room / 39.0) as usize + 4;
    rig.data.apps = (0..count).map(|i| view::AppButton { key: format!("app{i}"), ..app.clone() }).collect();
    rig.draw();
    assert!(rig.screens[0].pill_anchor().is_none());
    assert_eq!(rig.press(), Ok(()));
    assert_eq!(rig.at().0, 1);
    assert!(rig.pill.input_open());
}

#[test]
fn a_pill_scrolled_out_comes_back_and_closing_does_not_scroll() {
    let mut entries: Vec<BarEntry> = (0..20).map(|_| widget("weather")).collect();
    entries.insert(0, widget("echo"));
    let Some(mut rig) = rig("scroll", entries) else { return };
    let end = f64::from(rig.screens[0].max_scroll);
    assert!(end > 300.0, "{end}");
    rig.screens[0].scroll = end;
    rig.draw();
    assert!(rig.screens[0].pill_anchor().is_none());
    assert_eq!(rig.press(), Ok(()));
    assert_eq!(rig.at().1, 0.0);
    assert!(rig.pill.input_open());
    rig.screens[0].scroll = end;
    rig.draw();
    assert!(rig.screens[0].pill_away(&rig.data));
    assert_eq!(rig.press(), Ok(()));
    assert!(!rig.pill.input_open());
    assert_eq!(rig.at().1, end);
}

#[test]
fn spotlight_answers_only_when_no_pill_can_be_shown() {
    let Some(mut none) = rig("none", vec![widget("clock")]) else { return };
    assert_eq!(none.press(), Err("no pill in the layout"));
    // One composition per thread.
    drop(none);

    let Some(mut full) = rig("full", vec![widget("clock"), page_break(1), widget("echo")]) else { return };
    full.screens[0].fullscreen = true;
    full.screens[0].arrange();
    assert_eq!(full.press(), Err("a fullscreen app"));
    assert_eq!(full.at().0, 0);
    drop(full);

    // While the bar is edited its screens stay where the user put them.
    let Some(mut edited) = rig("edited", vec![widget("clock"), page_break(1), widget("echo")]) else { return };
    edited.data.edit = Some(Default::default());
    edited.screens[0].set_editing(true);
    assert_eq!(edited.press(), Err("the bar is being edited"));
    assert_eq!(edited.at().0, 0);
}

#[test]
fn a_last_screen_too_full_scrolls_to_the_pill_and_the_wheel_leaves_it_at_its_start() {
    let mut entries = vec![widget("clock"), page_break(1)];
    entries.extend((0..20).map(|_| widget("weather")));
    entries.push(widget("echo"));
    let Some(mut rig) = rig("overfull", entries) else { return };
    assert_eq!(rig.press(), Ok(()));
    let (page, scroll) = rig.at();
    assert!(page == 1 && scroll > 300.0, "{page} {scroll}");
    assert!(rig.pill.input_open() && !rig.screens[0].pill_away(&rig.data));
    let screen = &mut rig.screens[0];
    screen.wheel_along(-100.0, 10_000);
    assert_eq!((screen.page, screen.scroll), (1, scroll - 100.0));
    screen.wheel_along(-1e6, 20_000);
    assert_eq!((screen.page, screen.scroll), (1, 0.0));
    screen.wheel_along(-100.0, 30_000);
    assert_eq!(screen.page, 0);
    // The first screen itself never moves.
    screen.wheel_along(-100.0, 40_000);
    assert_eq!((screen.page, screen.scroll), (0, 0.0));
}

#[test]
fn switching_the_input_language_keeps_the_field_and_its_text() {
    use echo_core::{blur_hide::Front, pill_input::inline::FieldView, textbox::TextBox};
    let ms = std::time::Duration::from_millis;
    let Some(mut rig) = rig("language", vec![widget("echo")]) else { return };
    assert_eq!(rig.press(), Ok(()));
    let pill = &mut rig.pill;
    "helo".chars().for_each(|c| pill.typed(c));
    // The caret goes before the last letter.
    pill.key(0x25, false, false);
    let before = pill.field_view();
    pill.blurred();
    for (front, at) in [(Front::Other, 0), (Front::Picker, 50), (Front::Picker, 1500), (Front::Other, 1600)] {
        pill.follow_focus(front, false, ms(at));
        assert!(pill.keyboard_wanted(), "{front:?} {at}");
        assert!(pill.blur_wait(ms(at)).is_some(), "looked at again without an event");
    }
    pill.follow_focus(Front::Here, false, ms(1700));
    assert_eq!((pill.field_view(), pill.blur_wait(ms(1700))), (before, None));
    pill.typed('l');
    pill.key(0x23, false, false);
    pill.typed('ї');
    assert_eq!(pill.field_view(), FieldView::of(&TextBox::from_text("helloї"), true, false));

    // Echo's own windows and a tray menu do not count, another program does.
    pill.follow_focus(Front::Ours, false, ms(3000));
    pill.follow_focus(Front::Other, true, ms(5000));
    pill.follow_focus(Front::Other, false, ms(6000));
    assert!(pill.keyboard_wanted());
    pill.follow_focus(Front::Other, false, ms(6250));
    assert!(!pill.input_open() && pill.blur_wait(ms(6250)).is_none());
}

#[test]
fn a_click_elsewhere_on_the_bar_closes_the_field_at_once() {
    let Some(mut rig) = rig("elsewhere", vec![widget("echo")]) else { return };
    assert_eq!(rig.press(), Ok(()));
    rig.pill.leave(echo_core::pill_input::inline::FocusEvent::ClickElsewhere);
    assert!(!rig.pill.input_open());
}

#[test]
fn a_finished_currency_card_closes_when_leaving_for_good_or_clicking_elsewhere() {
    use echo_core::{
        blur_hide::Front,
        pill_input::inline::FocusEvent,
        widgets::{Load, Rates, Widget},
    };
    let ms = std::time::Duration::from_millis;
    let Some(mut rig) = rig("currency_blur", vec![widget("echo")]) else { return };
    let ready = Widget::Currency {
        crypto: false,
        query: (100.0, "USD".into(), "UAH".into()),
        state: Load::Ready(Rates { headline: "100.00 USD = 4150.00 UAH".into(), ..Rates::default() }),
    };

    assert_eq!(rig.press(), Ok(()));
    rig.pill.show_test_answer(&rig.gfx, &rig.theme, "/currency 100 usd uah", None, Some(ready.clone()));
    assert!(rig.pill.input_open() && rig.pill.covers_pill());

    rig.pill.blurred();
    for (front, at) in [(Front::Other, 0), (Front::Picker, 50), (Front::Picker, 1500), (Front::Other, 1600)] {
        rig.pill.follow_focus(front, false, ms(at));
        assert!(rig.pill.input_open() && rig.pill.covers_pill(), "{front:?} {at}");
    }
    rig.pill.follow_focus(Front::Here, false, ms(1700));
    rig.pill.follow_focus(Front::Ours, false, ms(3000));
    rig.pill.follow_focus(Front::Other, true, ms(5000));
    assert!(rig.pill.input_open() && rig.pill.covers_pill());

    rig.pill.follow_focus(Front::Other, false, ms(6000));
    assert!(rig.pill.input_open() && rig.pill.covers_pill());
    rig.pill.follow_focus(Front::Other, false, ms(6250));
    assert!(!rig.pill.input_open() && !rig.pill.covers_pill());

    assert_eq!(rig.press(), Ok(()));
    rig.pill.show_test_answer(&rig.gfx, &rig.theme, "/currency 100 usd uah", None, Some(ready));
    assert!(rig.pill.input_open() && rig.pill.covers_pill());
    rig.pill.leave(FocusEvent::ClickElsewhere);
    assert!(!rig.pill.input_open() && !rig.pill.covers_pill());

    let loading = Widget::Currency { crypto: false, query: (100.0, "USD".into(), "UAH".into()), state: Load::Loading };
    assert_eq!(rig.press(), Ok(()));
    rig.pill.show_test_answer(&rig.gfx, &rig.theme, "/currency 100 usd uah", None, Some(loading));
    rig.pill.leave(FocusEvent::ClickElsewhere);
    assert!(!rig.pill.input_open() && !rig.pill.covers_pill());

    assert_eq!(rig.press(), Ok(()));
    rig.pill.show_test_answer(&rig.gfx, &rig.theme, "2+2", Some("4"), None);
    rig.pill.leave(FocusEvent::ClickElsewhere);
    assert!(!rig.pill.input_open() && !rig.pill.covers_pill());
}

#[test]
fn streaming_answers_and_running_widgets_stay_when_the_field_lets_go() {
    use echo_core::{blur_hide::Front, commands::timers::Stopwatch, pill_input::inline::FocusEvent, widgets::Widget};
    let ms = std::time::Duration::from_millis;
    let Some(mut rig) = rig("keep_live", vec![widget("echo")]) else { return };

    assert_eq!(rig.press(), Ok(()));
    rig.pill.show_test_answer(&rig.gfx, &rig.theme, "why is the sky blue?", None, None);
    assert!(rig.pill.input_open() && rig.pill.covers_pill());
    rig.pill.leave(FocusEvent::ClickElsewhere);
    assert!(!rig.pill.input_open() && rig.pill.covers_pill());
    rig.pill.update(&rig.gfx, &rig.theme);
    assert!(rig.pill.covers_pill());

    rig.pill.close();
    assert_eq!(rig.press(), Ok(()));
    let mut watch = Stopwatch::default();
    watch.act(1_000_000, "start");
    rig.pill.show_test_answer(&rig.gfx, &rig.theme, "/stopwatch start", None, Some(Widget::Stopwatch { watch }));
    assert!(rig.pill.input_open() && rig.pill.covers_pill());
    rig.pill.blurred();
    rig.pill.follow_focus(Front::Other, false, ms(0));
    rig.pill.follow_focus(Front::Other, false, ms(250));
    assert!(!rig.pill.input_open() && rig.pill.covers_pill());
    rig.pill.update(&rig.gfx, &rig.theme);
    assert!(rig.pill.covers_pill());
}

#[test]
fn auto_hide_keeps_the_current_screen_while_hidden() {
    let entries = vec![widget("clock"), page_break(1), widget("clock")];
    let Some(mut rig) = rig("autohide_page", entries) else { return };
    let config = rig.screens[0].config;
    rig.screens[0].configure(&BarConfig { mode: BarMode::AutoHide, ..config });
    rig.screens[0].sync_visibility(Raise { desktop: true, ..Raise::default() }, None, 1000);
    rig.screens[0].show_page(1);
    rig.draw();
    assert_eq!((rig.screens[0].page, rig.screens[0].page_count), (1, 2));

    rig.screens[0].sync_visibility(Raise::default(), None, 2000);
    rig.screens[0].sync_visibility(Raise::default(), None, 3000);
    rig.draw();
    rig.draw();
    assert!(!rig.screens[0].bar.shown);
    assert_eq!((rig.screens[0].page, rig.screens[0].page_count), (1, 2));

    rig.screens[0].sync_visibility(Raise { desktop: true, ..Raise::default() }, None, 4000);
    rig.screens[0].sync_visibility(Raise { desktop: true, ..Raise::default() }, None, 5000);
    rig.draw();
    assert!(rig.screens[0].bar.shown);
    assert_eq!((rig.screens[0].page, rig.screens[0].page_count), (1, 2));
}

#[test]
fn fullscreen_in_reserve_mode_keeps_the_current_screen() {
    let entries = vec![widget("clock"), page_break(1), widget("clock")];
    let Some(mut rig) = rig("fullscreen_page", entries) else { return };
    rig.screens[0].show_page(1);
    rig.draw();
    assert_eq!((rig.screens[0].page, rig.screens[0].page_count), (1, 2));

    rig.screens[0].fullscreen = true;
    rig.screens[0].sync_visibility(Raise::default(), None, 1000);
    rig.draw();
    assert!(!rig.screens[0].bar.shown);
    assert_eq!((rig.screens[0].page, rig.screens[0].page_count), (1, 2));

    rig.screens[0].fullscreen = false;
    rig.screens[0].sync_visibility(Raise::default(), None, 2000);
    rig.screens[0].sync_visibility(Raise::default(), None, 3000);
    rig.draw();
    assert!(rig.screens[0].bar.shown);
    assert_eq!((rig.screens[0].page, rig.screens[0].page_count), (1, 2));
}

#[test]
fn hiding_a_scrolled_last_screen_keeps_both_page_and_scroll() {
    let mut entries = vec![widget("clock"), page_break(1)];
    entries.extend((0..20).map(|_| widget("weather")));
    entries.push(widget("echo"));
    let Some(mut rig) = rig("hide_scroll", entries) else { return };
    let config = rig.screens[0].config;
    rig.screens[0].configure(&BarConfig { mode: BarMode::AutoHide, ..config });
    rig.screens[0].sync_visibility(Raise { desktop: true, ..Raise::default() }, None, 1000);
    rig.screens[0].show_page(1);
    rig.draw();
    let scrolled = f64::from(rig.screens[0].max_scroll) / 2.0;
    assert!(scrolled > 100.0, "{scrolled}");
    rig.screens[0].scroll = scrolled;
    rig.draw();
    assert_eq!(rig.at(), (1, scrolled));

    rig.screens[0].sync_visibility(Raise::default(), None, 2000);
    rig.screens[0].sync_visibility(Raise::default(), None, 3000);
    rig.draw();
    assert!(!rig.screens[0].bar.shown);
    assert_eq!(rig.at(), (1, scrolled));

    rig.screens[0].sync_visibility(Raise { desktop: true, ..Raise::default() }, None, 4000);
    rig.screens[0].sync_visibility(Raise { desktop: true, ..Raise::default() }, None, 5000);
    rig.draw();
    assert!(rig.screens[0].bar.shown);
    assert_eq!(rig.at(), (1, scrolled));
}
