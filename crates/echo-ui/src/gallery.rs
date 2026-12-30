//! Every control in one view, with fixed demo data: golden snapshots here, PNG renders in `echo-gfx`.

use crate::controls::ButtonKind;
use crate::dialog::Confirm;
use crate::geom::{Insets, Point, Rect};
use crate::indicators::Tone;
use crate::layout::{CrossAlign, Dir, Size};
use crate::list::ListState;
use crate::menu::{MenuItem, MenuState};
use crate::select::SelectState;
use crate::slider::SliderSpec;
use crate::ui::Ui;
use echo_core::textbox::TextBox;

/// Logical size the gallery is laid out for.
pub const GALLERY_SIZE: Point = Point::new(960.0, 720.0);

const COL_W: f32 = 296.0;

fn menu_items() -> Vec<MenuItem<()>> {
    vec![
        MenuItem::new("Open", ()).shortcut("Enter"),
        MenuItem::new("Copy", ()).shortcut("Ctrl+C").glyph('\u{E8C8}'),
        MenuItem::new("Show labels", ()).checked(true),
        MenuItem::Separator,
        MenuItem::submenu("Move to", vec![MenuItem::new("Left edge", ()), MenuItem::new("Right edge", ())]),
        MenuItem::new("Unavailable", ()).disabled(),
    ]
}

/// Paints into the whole `GALLERY_SIZE` surface; the menu and dialog are drawn open on the right.
pub fn controls_gallery(ui: &mut Ui<'_, ()>) {
    let t = ui.theme();
    let all = ui.remaining();
    ui.fill(all, 0.0, t.bg);
    ui.set_static_carets(true);

    let column = |i: usize| Rect::new(all.x + 16.0 + i as f32 * (COL_W + 20.0), all.y + 16.0, COL_W, all.h - 32.0);

    // The modal samples are recorded first so the live controls stay reachable above them.
    let right = column(2);
    let dialog_area = Rect::new(right.x, right.y + 340.0, right.w, 220.0);
    ui.clip(dialog_area, t.radius_lg, |ui| {
        let d = Confirm {
            title: "Delete chat?",
            body: &["This cannot be undone."],
            confirm: "Delete",
            cancel: "Cancel",
            danger: true,
        };
        ui.confirm_dialog(dialog_area, d, (), ());
    });
    let mut menu = MenuState { open: Vec::new(), highlight: Some(1) };
    let menu_area = Rect::new(right.x, right.y, right.w, 320.0);
    ui.context_menu("Menu", Point::new(right.x + 8.0, right.y + 8.0), menu_area, &menu_items(), &mut menu);

    ui.region(column(0), Dir::Column, 8.0, CrossAlign::Start, |ui| {
        ui.row(Size::Fixed(32.0), 8.0, |ui| {
            ui.button_kind("Primary", ButtonKind::Primary, ());
            ui.button("Secondary", ());
            ui.button_kind("Subtle", ButtonKind::Subtle, ());
        });
        ui.row(Size::Fixed(32.0), 8.0, |ui| {
            ui.disabled(true, |ui| {
                ui.button_kind("Disabled", ButtonKind::Primary, ());
                ui.button("Disabled too", ());
            });
            ui.icon_button('\u{E767}', "Mute", ());
            ui.icon_button('\u{E713}', "Settings", ());
        });
        ui.toggle("Launch at startup", true, ());
        ui.toggle("Calm motion", false, ());
        ui.row(Size::Fixed(32.0), 16.0, |ui| {
            ui.checkbox("Checked", true, ());
            ui.checkbox("Unchecked", false, ());
        });
        ui.radio_group("Speed", &["Slow", "Normal", "Fast"], 1, |_| ());
        ui.slider("Volume", 40.0, SliderSpec::PERCENT);
        ui.select("Language", &["English", "Українська"], 0, &mut SelectState::default());
        let mut filled = TextBox::from_text("Привіт, Ехо");
        ui.text_field("Message", &mut filled, "Ask Echo");
        ui.text_field("Search apps", &mut TextBox::new(), "Search");
        ui.tabs("Sections", &["General", "Voice", "About"], 0, |_| ());
    });

    ui.region(column(1), Dir::Column, 10.0, CrossAlign::Start, |ui| {
        let area = ui.alloc(Size::FILL, Size::Fixed(180.0));
        ui.fill(area, t.radius_lg, t.card);
        ui.stroke(area, t.radius_lg, 1.0, t.card_line);
        let mut list = ListState { selected: Some(1), ..ListState::default() };
        ui.list("Chats", area.deflate(Insets::all(4.0)), &mut list, 100, |i| format!("Chat {}", i + 1));
        ui.row(Size::Fixed(20.0), 6.0, |ui| {
            ui.badge("Neutral", Tone::Neutral);
            ui.badge("Ready", Tone::Ok);
            ui.badge("Limit", Tone::Warn);
            ui.badge("Error", Tone::Danger);
        });
        ui.progress_bar("Download", Some(0.6));
        ui.progress_bar("Working", None);
        ui.row(Size::Fixed(48.0), 16.0, |ui| {
            for (name, v, tone) in [("CPU", 0.35, Tone::Accent), ("RAM", 0.8, Tone::Warn)] {
                let r = ui.alloc(Size::Fixed(48.0), Size::Fixed(48.0));
                ui.ring(name, r, v, tone);
            }
            let r = ui.alloc(Size::Fixed(140.0), Size::Fixed(40.0));
            ui.sparkline("Network", r, &[2.0, 5.0, 3.0, 8.0, 6.0, 9.0, 4.0, 7.0], 10.0, Tone::Accent);
        });
        let r = ui.alloc(Size::Fixed(100.0), Size::Fixed(28.0));
        ui.tooltip_bubble(r, "Tooltip");
    });
}
