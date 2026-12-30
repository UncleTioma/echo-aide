//! `--render clipboard`, with `-newest|-pictures|-texts|-files|-picture|-color|-many|-menu|-clear|-drop|-small|-empty|-none|-off|-off-empty|-hint`,
//! `clipboard-link` (a text with an address) with `-selected|-hover|-menu`, `clipboard-long`,
//! and `shelf`, with `-files|-missing|-empty`.

use std::path::Path;

use echo_core::{
    clip::{Body, FileRef, Filter, List, New, HISTORY, SHELF},
    i18n::{language, Language},
};
use echo_platform::clip::{service::local_clock, Lists, Which};
use echo_ui::{Input, MenuState, Rect, Role, Session, Theme};

use super::view::{self, large_id, thumb_id, Msg, State};
use crate::shell::canvas::{MeasuredCanvas, PainterCanvas};
use crate::shell::view::BarData;

/// Sat 26 Dec 2026 21:14 here, as on the sample bar, so that a picture never changes.
pub fn now() -> i64 {
    const MINUTE: i64 = 60_000;
    const UTC: i64 = 1_798_319_640_000;
    let ((_, day, hour, minute), _) = local_clock(UTC, UTC);
    let ahead = (i64::from(day) - 26) * 1440 + i64::from(hour) * 60 + i64::from(minute) - (21 * 60 + 14);
    UTC - ahead * MINUTE
}

fn file(path: &str, dir: bool) -> FileRef {
    FileRef { path: path.into(), dir, owned: false }
}

/// Newest last, as they were copied.
fn samples(uk: bool) -> Vec<(Body, &'static str, bool)> {
    let text = |t: &str| Body::Text { text: t.into(), more: false };
    let (note, long) = if uk {
        ("Зустріч перенесли на четвер, 15:30", "Привіт!\nНадсилаю оновлений план: спершу буфер обміну, далі полиця.\nГляньте, будь ласка, до вечора й напишіть, що варто змінити.")
    } else {
        ("The meeting moved to Thursday, 15:30", "Hi!\nHere is the updated plan: the clipboard first, then the shelf.\nPlease have a look by tonight and tell me what to change.")
    };
    vec![
        (text("git log --oneline --graph --decorate -20"), "Windows Terminal", true),
        (
            Body::Files(vec![
                file("D:\\Photos\\sea.jpg", false),
                file("D:\\Photos\\hills.jpg", false),
                file("D:\\Photos\\old", true),
            ]),
            "Explorer",
            false,
        ),
        (text("#e2a248"), "Figma", false),
        (text(note), "Telegram", false),
        (Body::Files(vec![file("D:\\Work\\Reports\\Budget 2026.xlsx", false)]), "Explorer", false),
        (Body::Image { width: 1840, height: 1035 }, "Snipping Tool", false),
        (text("https://learn.microsoft.com/windows/win32/dataxchg/clipboard"), "Firefox", false),
        (text(long), "Outlook", false),
    ]
}

/// A landscape in place of a real screenshot.
fn landscape(w: u32, h: u32) -> echo_gfx::Image {
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
            let hill = 0.62 + 0.12 * (fx * 7.0).sin();
            let rgb = if fy > hill { [58, 104, 84] } else { [90 + (fy * 120.0) as u8, 130 + (fy * 60.0) as u8, 200] };
            px.extend_from_slice(&[rgb[2], rgb[1], rgb[0], 255]);
        }
    }
    echo_gfx::Image::from_pbgra(w, h, px)
}

/// The newest copy on the pill: `shot`, `files`, `text`, `color` or `shelf`.
pub fn card(name: &str, data: &mut BarData) -> Option<()> {
    use super::pill::BarCard;
    use echo_core::clip::card::What;
    let (at, what) = match name {
        "shot" => (5, What::Screenshot),
        "files" => (1, What::Files),
        "text" => (3, What::Text),
        "color" => (2, What::Text),
        "shelf" => (4, What::Files),
        _ => return None,
    };
    let (body, source, _) = samples(language() == Language::Uk).swap_remove(at);
    let mut list = List::default();
    let id = list.reserve_id();
    let now = now();
    list.add(id, New { body, hash: 0, at: now, source: source.into(), bytes: 0, rich: false }, &HISTORY);
    let which = if name == "shelf" { Which::Shelf } else { Which::History };
    let mut card = BarCard::new(which, list.get(id)?.clone(), what);
    card.landed = true;
    card.clock = Some(now);
    if name == "shot" {
        let picture = |n: u32, w: u32, h: u32| (echo_ui::ImageId(0xC000_0000 + n), landscape(w, h));
        (card.thumb, card.large) = (Some(picture(0, 160, 90)), Some(picture(1, 480, 270)));
        data.images.extend(card.thumb.iter().chain(&card.large).cloned());
    }
    data.clip_card = Some(card);
    Some(())
}

/// A text like the ones copied from a shop, and one that has to be scrolled.
fn reading(uk: bool, long: bool) -> String {
    let link = "https://shop.example.com/catalog/digital-oscilloscope-four-channel?ref=SAMPLE-09&click_id=Ab1Cd2Ef3Gh4Jk5Lm6Np7Qr8St9U-Vw1Xy2Za3Bc4De5Fg6Hj";
    let (name, line) = if uk {
        (
            "Цифровий осцилограф  1 82526",
            "крок: увімкнути живлення й перевірити всі чотири канали, довідка на www.example.com/довідка.",
        )
    } else {
        (
            "Digital oscilloscope  1 82526",
            "step: switch the power on and check all four channels, help at www.example.com/help.",
        )
    };
    if !long {
        return format!("{name}\r\n{link}");
    }
    let lines = (1..=120).map(|i| format!("{i} {line}\n\tCH{}\t{}.5 V", i % 4 + 1, i % 7));
    format!("{name}\n{}", lines.collect::<Vec<_>>().join("\n"))
}

/// The lists behind a picture: samples in the history, three of them on the shelf, and one thing
/// that was only dropped.
fn lists(shot: &str, now: i64) -> Lists {
    let uk = language() == Language::Uk;
    let mut lists = Lists { on: !shot.contains("-off"), ..Default::default() };
    let new = |body, hash, minutes: i64, source: &str, bytes, rich| New {
        body,
        hash,
        at: now - minutes * 60_000,
        source: source.into(),
        bytes,
        rich,
    };
    if matches!(shot, "clipboard-empty" | "shelf-empty") {
        return lists;
    }
    if shot != "clipboard-off-empty" {
        let ages = [2900, 1500, 190, 64, 41, 18, 3, 0];
        for (i, ((body, source, pinned), minutes)) in samples(uk).into_iter().zip(ages).enumerate() {
            let id = lists.history.reserve_id();
            let bytes = if matches!(body, Body::Image { .. }) { 2_230_000 } else { 400 };
            lists.history.add(id, new(body.clone(), i as u128, minutes, source, bytes, i == 7), &HISTORY);
            lists.history.pin(id, pinned, &HISTORY);
            if [1, 4].contains(&i) {
                let id = lists.shelf.reserve_id();
                let _ = lists.shelf.put(id, new(body, i as u128, minutes, source, 0, false), &SHELF);
            }
        }
        let id = lists.shelf.reserve_id();
        let body = Body::Files(vec![file("D:\\Work\\Contract draft.pdf", false)]);
        let _ = lists.shelf.put(id, new(body, 90, 26, "", 0, false), &SHELF);
    }
    if shot.starts_with("clipboard-link") || shot == "clipboard-long" {
        let id = lists.history.reserve_id();
        let body = Body::Text { text: reading(uk, shot == "clipboard-long"), more: false };
        lists.history.add(id, new(body, 200, 0, "Google Chrome", 400, false), &HISTORY);
    }
    if shot.starts_with("clipboard-pictures") {
        for i in 0..14u32 {
            let (id, size) =
                (lists.history.reserve_id(), [(1840, 1035), (1212, 873), (640, 900), (2560, 1080)][i as usize % 4]);
            let body = Body::Image { width: size.0, height: size.1 };
            let source = ["Snipping Tool", "Firefox", "Figma"][i as usize % 3];
            lists.history.add(id, new(body, 100 + u128::from(i), i64::from(i) * 37, source, 900_000, false), &HISTORY);
        }
        let id = lists.shelf.reserve_id();
        let _ = lists.shelf.put(id, new(Body::Image { width: 1212, height: 873 }, 101, 37, "", 0, false), &SHELF);
        lists.history.pin(20, true, &HISTORY);
    }
    lists
}

pub fn state(shot: &str) -> Option<State> {
    let now = now();
    let lists = lists(shot, now);
    let filter = match shot {
        "clipboard-pictures" => Filter::Pictures,
        "clipboard-texts" => Filter::Texts,
        "clipboard-files" => Filter::Files,
        _ if shot.starts_with("shelf") => Filter::Shelf,
        _ => Filter::All,
    };
    let mut state = State { filter, clock: Some(now), ..Default::default() };
    // Ids follow the copies, 1 is the oldest sample; its hash is one less.
    let key = |id: u64| id - 1;
    let choose = |state: &mut State, id: u64| state.selection.only(key(id));
    match shot {
        "clipboard"
        | "clipboard-hint"
        | "clipboard-drop"
        | "clipboard-empty"
        | "clipboard-off"
        | "clipboard-off-empty"
        | "clipboard-pictures"
        | "clipboard-texts"
        | "clipboard-files"
        | "clipboard-newest"
        | "shelf"
        | "shelf-empty" => {}
        "clipboard-link"
        | "clipboard-link-selected"
        | "clipboard-link-hover"
        | "clipboard-link-menu"
        | "clipboard-long" => choose(&mut state, 201),
        "clipboard-none" => {
            state.query.insert("zebra");
        }
        "clipboard-picture" | "clipboard-menu" | "clipboard-clear" => choose(&mut state, 6),
        "clipboard-small" => {
            choose(&mut state, 6);
            state.size = view::fit(echo_ui::Point::new(620.0, 360.0));
        }
        "clipboard-color" => choose(&mut state, 3),
        "clipboard-many" => {
            choose(&mut state, 8);
            state.selection.toggle(key(6));
            state.selection.toggle(key(5));
        }
        "shelf-files" => choose(&mut state, 2),
        "shelf-missing" => {
            choose(&mut state, 5);
            state.missing.insert((Which::Shelf, 2));
        }
        _ => return None,
    }
    if matches!(shot, "clipboard" | "clipboard-drop") {
        choose(&mut state, 6);
    }
    if shot == "clipboard-hint" {
        state.hint = Some(view::hint_text("1d"));
    }
    state.drop_over = shot == "clipboard-drop";
    state.confirm = shot == "clipboard-clear";
    if shot == "clipboard-menu" {
        state.menu = Some((echo_ui::Point::new(150.0, 262.0), MenuState { highlight: Some(0), ..Default::default() }));
    }
    for e in &lists.history.entries {
        if let Body::Image { width, height } = e.body {
            let small = |side: u32| (side * width / width.max(height), side * height / width.max(height));
            let ((w, h), (large_w, large_h)) = (small(160), small(800));
            state.images.insert(thumb_id((Which::History, e.id)), landscape(w, h));
            state.images.insert(large_id((Which::History, e.id)), landscape(large_w, large_h));
        }
    }
    state.sizes.insert((Which::Shelf, 3), 482_000);
    state.sizes.insert((Which::History, 5), 38_400);
    state.refresh(&lists, now);
    state.reveal();
    let text = &mut state.text;
    match shot {
        "clipboard-link-selected" => {
            let place = |n: usize| text.reader.text().char_indices().nth(n).map_or(0, |(i, _)| i);
            let (from, to) = (place(9), place(118));
            text.reader.press(from, 1, false);
            text.reader.reach(to);
        }
        "clipboard-long" => {
            text.offset = 900.0;
            let at = text.reader.text().find("10 ").unwrap_or(0);
            text.reader.press(at, 3, false);
            let at = text.reader.text().find("\n12 ").unwrap_or(0);
            text.reader.press(at, 3, true);
        }
        _ => {}
    }
    Some(state)
}

pub fn run(shot: &str, path: &Path, theme: &Theme, scale: f32) -> Result<(), String> {
    let mut state = state(shot).ok_or_else(|| format!("unknown render view '{shot}'"))?;
    let theme = &view::theme(theme);
    let bounds = Rect::new(0.0, 0.0, state.size.x, state.size.y);
    let gfx = echo_gfx::Gfx::new().map_err(|e| e.to_string())?;
    let bytes = echo_gfx::render_png(bounds.w, bounds.h, scale, None, |p| {
        let images = state.images.clone();
        let mut canvas = PainterCanvas::new(p).with_images(&images);
        let mut session = Session::<Msg>::new();
        // What lies under a pointer is known only after a first pass.
        if shot.starts_with("clipboard-link-") {
            let mut first = MeasuredCanvas::new(&gfx);
            session
                .paint(&mut first, theme, scale, &Input::default(), &[], bounds, |ui| drop(view::view(ui, &mut state)));
        }
        let link = session.frame().hits.iter().find(|h| h.role == Role::Link).map(|h| h.rect.center());
        let mut input = Input::default();
        match (shot, link) {
            ("clipboard-link-hover", Some(at)) => input = Input::at(at),
            ("clipboard-link-menu", Some(at)) => {
                state.text_menu = Some(state.text.link_at(at));
                state.menu = Some((at, MenuState { highlight: Some(0), ..Default::default() }));
            }
            _ => {}
        }
        let events = session.step(&input);
        session.paint(&mut canvas, theme, scale, &input, &events, bounds, |ui| {
            view::backdrop(ui, bounds);
            view::view(ui, &mut state);
        });
        canvas.error.map_or(Ok(()), Err)
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}
