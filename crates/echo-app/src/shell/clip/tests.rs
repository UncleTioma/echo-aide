use super::*;
use echo_core::clip::FileRef;
use echo_gfx::windows::Win32::{
    Foundation::{LPARAM, WPARAM},
    UI::WindowsAndMessaging::{
        SendMessageW, WM_CHAR, WM_CONTEXTMENU, WM_KEYDOWN, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MOUSEMOVE, WM_MOUSEWHEEL,
        WM_RBUTTONUP,
    },
};
use echo_platform::clip::{
    formats::{Format, Source},
    store::Store,
};
use echo_ui::{Key, KeyPress, Mods};
use std::time::{Duration, Instant};
use view::Act;

#[test]
fn the_bar_takes_drops_only_on_its_spots() {
    let s = DropState::default();
    *s.spots.borrow_mut() = vec![Rect::new(10, 10, 20, 20)];
    assert!(!s.hear(Over::At { x: 5, y: 15 }));
    assert_eq!(s.over.get(), Some(false), "the bar still shows where to drop");
    assert!(s.hear(Over::At { x: 15, y: 15 }));
    assert_eq!(s.over.get(), Some(true));
    s.hear(Over::Leave);
    assert_eq!(s.over.get(), None);
    s.hear(Over::At { x: 15, y: 15 });
    s.hear(Over::Dropped { x: 15, y: 15, own: true });
    assert!(s.own.take() && s.over.get().is_none());
}

#[test]
fn drop_state_tracks_pin_enter_over_leave_and_drop() {
    let s = DropState::default();
    *s.pin_area.borrow_mut() = Some((Rect::new(0, 0, 200, 40), vec![Rect::new(100, 0, 150, 40)]));
    let files = vec![PathBuf::from(r"C:\app.exe")];
    assert!(s.hear_pin(PinDrop::Enter(files.clone())));
    assert_eq!(s.pin_enter.borrow_mut().take(), Some(files.clone()));
    assert!(s.hear_pin(PinDrop::At { x: 50, y: 20 }));
    assert_eq!(s.pin_over.get(), Some((50, 20)));
    assert!(!s.hear_pin(PinDrop::At { x: 120, y: 20 }));
    assert_eq!(s.pin_over.get(), None);
    assert!(!s.hear_pin(PinDrop::Leave));
    assert!(s.pin_left.take());
    assert!(s.hear_pin(PinDrop::Drop { x: 50, y: 20, files: files.clone() }));
    assert_eq!(s.pin_drop.borrow_mut().take(), Some(PinDropFiles { x: 50, y: 20, files }));
}

fn acts(shot: &str) -> Vec<Act> {
    render::state(shot).unwrap().acts().into_iter().map(|(a, _)| a).collect()
}

#[test]
fn an_entry_offers_what_makes_sense_for_it() {
    use Act::*;
    assert_eq!(acts("clipboard-picture"), [Paste, Copy, Open, Edit, Attach, Shelve, Pin, Delete]);
    assert_eq!(acts("clipboard-color"), [Paste, Copy, Attach, Shelve, Pin, Delete]);
    assert_eq!(acts("clipboard-newest"), [Paste, PastePlain, Copy, Attach, Shelve, Pin, Delete], "it has formatting");
    assert_eq!(acts("clipboard-many"), [Paste, Copy, Attach, Shelve, Delete], "pin and open are for one");
    // Several files: the folder, but not one of them by chance.
    assert_eq!(acts("shelf-files"), [Paste, PastePlain, Copy, Reveal, Attach, Shelve, Pin, Delete, DragAll]);
    assert_eq!(
        acts("shelf-missing"),
        [PastePlain, Reveal, Shelve, Pin, Delete, DragAll],
        "a file that went is only removed"
    );
    assert!(acts("clipboard-none").is_empty());
}

#[test]
fn the_newest_is_chosen_even_below_pinned_ones() {
    let s = render::state("clipboard-newest").unwrap();
    assert!(s.rows[0].pinned && s.selection.current == Some(s.rows[1].key));
    // What is on the shelf stays out of "Clear", and so does what is pinned.
    assert_eq!((s.total, s.shelf_count, s.to_clear), (9, 3, 5));
    let off = render::state("clipboard-off").unwrap();
    assert!(off.rows.iter().all(view::Row::on_shelf) && off.clears_shelf());
    assert_eq!((off.rows.len(), off.stored, off.to_clear), (3, 8, 3));
}

#[test]
fn arrows_go_both_ways_in_the_grid() {
    use echo_ui::Key::*;
    let mut s = render::state("clipboard-pictures").unwrap();
    assert_eq!(s.rows.len(), 15, "three full lines and one of three");
    let mut go = |from: usize, key| {
        s.selection.only(s.rows[from].key);
        s.step(key)
    };
    assert_eq!([go(5, Left), go(5, Right), go(5, Up), go(5, Down)], [Some(4), Some(6), Some(1), Some(9)]);
    assert_eq!([go(0, Left), go(2, Up), go(14, Right), go(13, Down)], [Some(0), Some(2), Some(14), Some(13)]);
    assert_eq!(go(11, Down), Some(14), "a shorter last line still takes the step");
    assert_eq!([go(14, PageUp), go(1, PageDown)], [Some(6), Some(9)]);
    assert_eq!([go(3, Home), go(3, Enter)], [None, None]);
    let list = render::state("clipboard").unwrap();
    assert_eq!((list.step(Down), list.step(Up), list.step(Right)), (Some(4), Some(2), None));
}

#[test]
fn the_window_fits_small_screens() {
    let p = echo_ui::Point::new;
    assert_eq!(view::fit(p(1900.0, 1000.0)), view::SIZE);
    assert_eq!(view::fit(p(667.0, 344.0)), p(667.0, 344.0));
    for (w, h) in [(840.0, 580.0), (667.0, 344.0), (440.0, 320.0)] {
        for shot in ["clipboard", "clipboard-pictures", "clipboard-off"] {
            let mut s = render::state(shot).unwrap();
            s.size = p(w, h);
            let list = s.lay().list;
            assert!(list.w > 200.0 && list.h > 100.0 && list.bottom() < h - 40.0, "{shot} {w}");
            s.selection.only(s.rows[s.rows.len() - 1].key);
            s.reveal();
            assert_eq!(s.offset, s.max_offset());
        }
    }
}

#[test]
fn a_new_entry_flies_to_the_pill_and_leaves_nothing_behind() {
    use echo_core::clip::card::Facts;
    let gfx = Gfx::new().expect("compositor");
    let theme = crate::shell::look::theme(echo_core::appearance::ThemeChoice::Dark);
    let dir = std::env::temp_dir().join(format!("echo-card-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("sea.png");
    std::fs::write(&path, echo_gfx::encode_png(2, 2, &[9, 9, 9, 255].repeat(4)).unwrap()).unwrap();
    let mut settings = Settings { clipboard_history_enabled: true, ..Default::default() };
    let mut data = BarData::default();
    let pictures = data.images.len();
    let mut clip = Clip::new(&dir, &settings);
    let facts = Facts { show: Show::All, taken: false, fullscreen: false, seen: true, motion: true };
    let drop_file = |clip: &mut Clip, data: &mut BarData, at: u64| {
        let file = FileRef { path: path.to_string_lossy().into(), dir: false, owned: false };
        clip.service().1.put(Box::new(Nothing), vec![file], "Explorer".into());
        let start = Instant::now();
        while clip.waiting.is_none() {
            assert!(start.elapsed() < Duration::from_secs(10), "the shelf did not answer");
            std::thread::sleep(Duration::from_millis(5));
            clip.update(&gfx, &theme, data);
        }
        clip.sync_card(facts, false, Duration::from_secs(at), data)
    };
    let news = drop_file(&mut clip, &mut data, 10);
    assert!(news.changed && news.fly);
    assert!(!data.clip_card.as_ref().unwrap().landed, "the pill is as usual until it lands");
    clip.sync_card(facts, false, Duration::from_millis(10_500), &mut data);
    assert!(data.clip_card.as_ref().unwrap().landed);
    let start = Instant::now();
    while data.clip_card.as_ref().unwrap().large.is_none() {
        assert!(start.elapsed() < Duration::from_secs(10), "no picture");
        std::thread::sleep(Duration::from_millis(5));
        clip.update(&gfx, &theme, &mut data);
    }
    // Resting the pointer on it opens the preview once and keeps the card.
    assert!(!clip.sync_card(facts, true, Duration::from_secs(11), &mut data).preview);
    assert!(clip.sync_card(facts, true, Duration::from_secs(12), &mut data).preview);
    assert!(!clip.sync_card(facts, true, Duration::from_secs(60), &mut data).preview);
    assert!(data.clip_card.is_some() && clip.next_wake(Duration::from_secs(60)).is_none());
    clip.sync_card(facts, false, Duration::from_secs(61), &mut data);
    clip.sync_card(facts, false, Duration::from_secs(63), &mut data);
    assert!(data.clip_card.is_none() && data.images.len() == pictures);

    settings.clipboard_pill = "off".into();
    clip.apply(&settings);
    assert!(!drop_file(&mut clip, &mut data, 90).changed && data.clip_card.is_none());
    drop(clip);
    let _ = std::fs::remove_dir_all(dir);
}

/// A drop that carries only files.
struct Nothing;
impl Source for Nothing {
    fn has(&self, _: Format) -> bool {
        false
    }
    fn bytes(&self, _: Format, _: usize) -> Option<Vec<u8>> {
        None
    }
}

/// The window on a folder of its own.
struct Bench {
    gfx: Gfx,
    theme: Theme,
    dir: PathBuf,
    clip: Clip,
    effects: Vec<Effect>,
}

impl Bench {
    /// Lists as an earlier Echo left them: the names, the oldest first; pinned with `!`.
    fn new(name: &str, on: bool, history: &[&str], shelf: &[&str]) -> Bench {
        use echo_core::clip::{hash_of, Body, List, New, HISTORY};
        let dir = std::env::temp_dir().join(format!("echo-clip-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (folder, names, later) in [("clipboard", history, 0), ("shelf", shelf, 500)] {
            if names.is_empty() {
                continue;
            }
            let mut list = List::default();
            for (i, name) in names.iter().enumerate() {
                let text = name.trim_end_matches('!');
                let id = list.reserve_id();
                let body = Body::Text { text: text.into(), more: false };
                let at = now_ms() - 100_000 + i as i64 * 1000 + later;
                let new = New {
                    body,
                    hash: hash_of("text", text.as_bytes()),
                    at,
                    source: String::new(),
                    bytes: 9,
                    rich: false,
                };
                list.add(id, new, &HISTORY);
                list.pin(id, text != *name, &HISTORY);
            }
            Store::new(dir.join(folder), Arc::new(Dpapi)).save_bytes(&list.to_bytes());
        }
        let clip = Clip::new(&dir, &Settings { clipboard_history_enabled: on, ..Default::default() });
        let gfx = Gfx::new().expect("compositor");
        let theme = crate::shell::look::theme(echo_core::appearance::ThemeChoice::Dark);
        let mut b = Bench { gfx, theme, dir, clip, effects: Vec::new() };
        if !history.is_empty() || !shelf.is_empty() {
            b.wait("the lists", |c| {
                let lists = c.service.as_ref().unwrap().0.lists();
                (lists.history.entries.len(), lists.shelf.entries.len()) == (history.len(), shelf.len())
                    && lists.on == on
            });
        }
        b
    }

    fn update(&mut self) {
        self.effects.extend(self.clip.update(&self.gfx, &self.theme, &mut BarData::default()));
    }

    fn wait(&mut self, what: &str, done: impl Fn(&Clip) -> bool) {
        let start = Instant::now();
        while !done(&self.clip) {
            assert!(start.elapsed() < Duration::from_secs(10), "{what}");
            std::thread::sleep(Duration::from_millis(5));
            self.update();
        }
    }

    /// Win+V, or the shelf's button.
    fn toggle(&mut self, shelf: bool) {
        self.clip.toggle(&self.gfx, &self.theme, shelf, None);
        self.update();
    }

    fn popup(&mut self) -> &mut Popup {
        self.clip.popup.as_mut().expect("open")
    }

    fn send(&mut self, msg: u32, code: usize, lp: isize) {
        let window = self.popup().window();
        // SAFETY: a message to this thread's own window.
        unsafe { SendMessageW(window, msg, Some(WPARAM(code)), Some(LPARAM(lp))) };
        self.update();
    }

    fn key(&mut self, code: usize) {
        self.send(WM_KEYDOWN, code, 0);
    }

    /// A key with others held, which messages cannot say.
    fn chord(&mut self, key: Key, ctrl: bool, shift: bool) {
        let press = KeyPress { key, mods: Mods { ctrl, shift, alt: false } };
        let (popup, (service, _)) = self.clip.popup.as_mut().zip(self.clip.service.as_ref()).expect("open");
        assert!(popup.key(press, service, None, &mut self.effects), "{key:?}");
        self.update();
    }

    /// The middle of what is called `name`, moved by `dx`, as a message carries it.
    fn at(&mut self, name: &str, dx: f32) -> isize {
        let tree = self.popup().tree();
        let names = || tree.nodes.iter().map(|n| &n.name).collect::<Vec<_>>();
        let node = tree.nodes.iter().find(|n| n.name == name).unwrap_or_else(|| panic!("no {name} in {:?}", names()));
        let (scale, at) = (self.popup().scale(), node.rect.center());
        ((at.y * scale) as isize) << 16 | ((at.x + dx) * scale) as isize
    }

    fn click(&mut self, name: &str) {
        let at = self.at(name, 0.0);
        self.send(WM_LBUTTONDOWN, 1, at);
        self.send(WM_LBUTTONUP, 0, at);
    }

    fn hover(&mut self, name: &str, dx: f32) {
        let at = self.at(name, dx);
        self.send(WM_MOUSEMOVE, 0, at);
    }

    /// A click with Ctrl or Shift held, which messages cannot say.
    fn pick(&mut self, title: &str, ctrl: bool, shift: bool) {
        let key = self.popup().state.rows.iter().find(|r| r.title == title).expect("shown").key;
        let (popup, (service, _)) = self.clip.popup.as_mut().zip(self.clip.service.as_ref()).expect("open");
        popup.click(key, Mods { ctrl, shift, alt: false }, service, None);
        self.update();
    }

    fn chosen_titles(&mut self) -> Vec<String> {
        self.popup().state.chosen().iter().map(|r| r.title.clone()).collect()
    }

    fn titles(&mut self) -> Vec<String> {
        self.popup().state.rows.iter().map(|r| r.title.clone()).collect()
    }

    fn chosen(&mut self) -> String {
        self.popup().state.current.as_ref().map(|(e, _)| e.title()).unwrap_or_default()
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        self.clip.close();
        self.clip.service = None;
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn both_ways_in_open_and_close_whatever_is_shown() {
    let mut b = Bench::new("ways", true, &["old", "both", "pinned!", "new"], &["both", "dropped"]);
    for filter in Filter::ALL {
        b.toggle(false);
        let state = &b.popup().state;
        assert_eq!((state.filter, state.query.text(), state.offset), (Filter::All, "", 0.0));
        assert_eq!(b.chosen(), "new");
        b.click(match filter {
            Filter::Shelf => "Shelf · 2",
            f => f.label(),
        });
        assert_eq!(b.popup().state.filter, filter);
        // The text typed before does not stay for the next time.
        b.send(WM_CHAR, 'o' as usize, 0);
        assert_eq!(b.clip.bar(None).open, Some(filter == Filter::Shelf));
        b.toggle(false);
        assert!(b.clip.popup.is_none(), "Win+V closes from {filter:?}");

        b.toggle(false);
        b.click(match filter {
            Filter::Shelf => "Shelf · 2",
            f => f.label(),
        });
        if filter != Filter::Shelf {
            b.toggle(true);
            assert_eq!(b.popup().state.filter, Filter::Shelf, "the shelf's button switches from {filter:?}");
        }
        assert_eq!(b.titles(), ["dropped", "both"]);
        b.toggle(true);
        assert!(b.clip.popup.is_none());
    }
    b.toggle(true);
    assert_eq!((b.popup().state.filter, b.chosen()), (Filter::Shelf, "dropped".to_string()));
}

#[test]
fn the_shelf_survives_clear_and_wipe_and_gives_things_back() {
    let mut b = Bench::new("clear", true, &["old", "both", "pinned!", "new"], &["both", "dropped"]);
    b.toggle(false);
    assert_eq!(b.titles(), ["pinned", "new", "dropped", "both", "old"]);
    b.click("Clear the history. Pinned entries and the shelf stay");
    assert!(b.popup().state.confirm);
    b.key(0x1B);
    assert!(!b.popup().state.confirm, "Esc answers the question and leaves the window");
    assert_eq!(b.titles().len(), 5);
    b.click("Clear the history. Pinned entries and the shelf stay");
    b.click("Clear");
    b.wait("cleared", |c| c.popup.as_ref().unwrap().state.total == 3);
    assert_eq!(b.titles(), ["pinned", "dropped", "both"]);

    // Off the shelf: what was copied stays, and goes back on it.
    b.key(0x28);
    assert_eq!(b.chosen(), "both");
    b.click("Take off the shelf");
    b.wait("off the shelf", |c| c.popup.as_ref().unwrap().state.shelf_count == 1);
    assert_eq!(b.titles(), ["pinned", "dropped", "both"]);
    b.click("Put on the shelf");
    b.wait("on the shelf", |c| c.popup.as_ref().unwrap().state.shelf_count == 2);
    assert_eq!((b.titles().len(), b.chosen()), (3, "both".into()));

    b.clip.wipe_history();
    b.wait("wiped", |c| c.popup.as_ref().unwrap().state.total == 2);
    assert_eq!(b.titles(), ["dropped", "both"]);
    b.click("Shelf · 2");
    b.click("Clear the shelf. Pinned entries stay");
    b.click("Clear");
    b.wait("the shelf is cleared", |c| c.shelf_count() == 0);
}

#[test]
fn with_the_history_off_only_the_shelf_is_there() {
    let mut b = Bench::new("off", false, &["secret", "both"], &["both"]);
    b.toggle(true);
    b.click("All");
    assert_eq!(b.titles(), ["both"]);
    let names: Vec<String> = b.popup().tree().nodes.iter().map(|n| n.name.clone()).collect();
    assert!(names.iter().any(|n| n.starts_with("Clipboard history is off")), "{names:?}");
    b.click("Turn on");
    assert_eq!(std::mem::take(&mut b.effects), [Effect::TurnOn]);
    b.clip.apply(&Settings { clipboard_history_enabled: true, ..Default::default() });
    b.wait("the history is back", |c| c.popup.as_ref().unwrap().state.total == 2);
    assert_eq!(b.titles(), ["both", "secret"]);
}

#[test]
fn keys_menu_and_clicks_reach_the_entries() {
    let mut b = Bench::new("keys", true, &["one", "two", "three"], &["two"]);
    b.toggle(false);
    b.key(0x28);
    assert_eq!(b.chosen(), "two");
    b.chord(Key::Down, false, true);
    assert_eq!(b.popup().state.selection.len(), 2);
    b.key(0x26);
    // Through the filters and back.
    b.chord(Key::Tab, true, true);
    assert_eq!((b.popup().state.filter, b.chosen()), (Filter::Shelf, "two".to_string()));
    b.chord(Key::Tab, true, false);
    b.chord(Key::Tab, true, false);
    assert_eq!(b.popup().state.filter, Filter::Pictures);
    b.chord(Key::Tab, true, true);

    // The menu key; the menu has the arrows, Esc closes it and not the window.
    b.send(WM_CONTEXTMENU, 0, -1);
    assert!(b.popup().state.menu.is_some());
    b.key(0x28);
    assert_eq!(b.chosen(), "three", "the list does not move under the menu");
    b.key(0x1B);
    assert!(b.popup().state.menu.is_none());
    b.send(WM_CONTEXTMENU, 0, -1);
    b.key(0x23);
    b.key(0x0D);
    b.wait("deleted from the menu", |c| c.popup.as_ref().unwrap().state.total == 2);
    assert_eq!(b.titles(), ["two", "one"]);

    b.click("one, 1 min");
    assert!(b.clip.popup.is_none(), "one click pastes and closes");
}

#[test]
fn the_pointer_chooses_only_when_it_moves() {
    let mut b = Bench::new("hover", true, &["one", "two", "three", "four"], &[]);
    b.toggle(false);
    let (one, two, three) = ("one, 1 min", "two, 1 min", "three, 1 min");
    // Opened under a resting pointer.
    let at = b.at(two, 0.0);
    b.popup().seen = Some(echo_ui::Point::new((at & 0xFFFF) as f32, (at >> 16) as f32));
    b.hover(two, 0.0);
    assert_eq!(b.chosen(), "four");
    b.hover(two, 3.0);
    assert_eq!(b.chosen(), "two");
    // The keys win until it moves again, and what changes under it does not count.
    b.key(0x26);
    assert_eq!(b.chosen(), "three");
    b.hover(two, 3.0);
    b.send(WM_MOUSEWHEEL, 120 << 16, 0);
    assert_eq!(b.chosen(), "three");
    // Over the row's own icons and across to the card the row stays chosen.
    b.hover(two, 0.0);
    b.hover(two, 150.0);
    b.hover("Paste", 0.0);
    b.hover("Put on the shelf", 0.0);
    assert_eq!(b.chosen(), "two");

    // Not under a menu or the question.
    b.send(WM_CONTEXTMENU, 0, -1);
    b.hover(one, 0.0);
    assert_eq!(b.chosen(), "two");
    b.key(0x1B);
    b.hover(one, 0.0);
    assert_eq!(b.chosen(), "two", "it rests where it was when the menu closed");
    b.popup().state.confirm = true;
    b.hover(three, 0.0);
    b.popup().state.confirm = false;
    assert_eq!(b.chosen(), "two");
    // Nor with the button down, on the way to a drag.
    let at = b.at(two, 0.0);
    b.send(WM_LBUTTONDOWN, 1, at);
    b.hover(two, 2.0);
    b.hover(three, 0.0);
    assert_eq!(b.chosen(), "two");
    let at = b.at(three, 0.0);
    b.send(WM_LBUTTONUP, 0, at);
    assert!(b.popup().pasted.is_empty(), "let go elsewhere, or dragged");
}

#[test]
fn a_click_pastes_once_and_several_wait_for_it() {
    let mut b = Bench::new("click", true, &["one", "two", "three", "four"], &["two"]);
    b.toggle(false);
    b.popup().state.keep_open = true;
    let id = |b: &mut Bench, title: &str| {
        let row = b.popup().state.rows.iter().find(|r| r.title == title).expect("shown").clone();
        echo_platform::clip::spots(row.place).next().unwrap()
    };
    let (one, three) = (id(&mut b, "one"), id(&mut b, "three"));
    // Ctrl and Shift choose; the pointer leaves that alone, even a single one.
    b.pick("four", true, false);
    b.hover("one, 1 min", 0.0);
    assert_eq!(b.chosen_titles(), ["four"]);
    b.pick("three", true, false);
    b.hover("one, 1 min", 5.0);
    assert_eq!(b.chosen_titles(), ["four", "three"]);
    b.pick("one", false, true);
    assert_eq!(b.chosen_titles(), ["three", "two", "one"]);
    b.hover("four, 1 min", 0.0);
    assert_eq!(b.chosen_titles().len(), 3);
    assert!(b.popup().pasted.is_empty());

    // A plain click takes only its own row; the second one of a double click does nothing.
    b.click("three, 1 min");
    b.click("three, 1 min");
    assert_eq!(b.popup().pasted, [vec![three]]);
    assert_eq!(b.chosen_titles(), ["three"]);
    // Another row right after it is another click.
    b.hover("one, 1 min", 0.0);
    b.click("one, 1 min");
    assert_eq!(b.popup().pasted, [vec![three], vec![one]]);
    assert!(b.clip.popup.is_some(), "kept open");

    // The icons, the card's buttons and the right button do not paste.
    b.hover("two, 1 min, On the shelf", 0.0);
    b.click("Copy");
    b.click("Pin");
    let at = b.at("two, 1 min, On the shelf", 0.0);
    b.send(WM_CONTEXTMENU, 0, -1);
    b.key(0x1B);
    b.send(WM_MOUSEMOVE, 0, at);
    assert_eq!(b.popup().pasted.len(), 2);

    b.popup().state.keep_open = false;
    b.toggle(true);
    b.click("two, 1 min, Pinned, On the shelf");
    assert!(b.clip.popup.is_none(), "it pastes from the shelf too");
}

#[test]
fn the_window_marks_missing_files_and_follows_the_focus() {
    let mut b = Bench::new("focus", false, &[], &[]);
    assert!(b.clip.service.is_none(), "nothing runs while it is off and empty");
    for name in ["sea.jpg", "budget.xlsx"] {
        let file = FileRef { path: format!("D:\\gone\\{name}"), dir: false, owned: false };
        b.clip.service().1.put(Box::new(Nothing), vec![file], "Explorer".into());
    }
    b.wait("two entries", |c| c.shelf_count() == 2);
    b.toggle(true);
    b.wait("both files are missing", |c| c.popup.as_ref().is_some_and(|p| p.state.missing.len() == 2));
    assert_eq!(b.clip.bar(None), BarClip { shelf: 2, open: Some(true), over: None });
    b.update();
    let names: Vec<String> = b.popup().tree().nodes.iter().map(|n| n.name.clone()).collect();
    assert!(names.iter().any(|n| n.starts_with("sea.jpg") && n.ends_with("Missing")), "{names:?}");

    // A file that went cannot be pasted: the window stays and shows it.
    let name = names.iter().find(|n| n.starts_with("sea.jpg")).expect("shown").clone();
    b.click(&name);
    assert_eq!(b.chosen(), "sea.jpg");
    assert!(b.popup().pasted.is_empty() && !b.popup().closed);

    // Typing searches at once: the field has the keyboard.
    for c in "sea".bytes() {
        b.send(WM_CHAR, c.into(), 0);
    }
    let state = &b.popup().state;
    assert_eq!((state.query.text(), state.rows.len()), ("sea", 1));

    // Win+Space takes the focus and gives it back; another program keeps it.
    use echo_core::blur_hide::Front;
    let ms = |n| Duration::from_secs(1000) + Duration::from_millis(n);
    let popup = b.popup();
    for (front, at) in
        [(Front::Here, 0), (Front::Other, 10), (Front::Picker, 90), (Front::Picker, 4000), (Front::Here, 4100)]
    {
        popup.follow_focus(front, ms(at));
        assert!(!popup.closed, "{front:?} {at}");
    }
    popup.state.keep_open = true;
    popup.follow_focus(Front::Other, ms(5000));
    popup.follow_focus(Front::Other, ms(9000));
    assert!(!popup.closed, "kept open");
    popup.state.keep_open = false;
    popup.follow_focus(Front::Other, ms(9100));
    assert!(!popup.closed);
    popup.follow_focus(Front::Other, ms(9350));
    assert!(std::mem::take(&mut popup.closed));
    popup.follow_focus(Front::Here, ms(9400));

    // A press on the bar closes it too, unless it is kept open.
    popup.state.keep_open = true;
    b.clip.bar_pressed();
    assert!(b.clip.popup.is_some());
    b.popup().state.keep_open = false;
    b.clip.bar_pressed();
    assert!(b.clip.popup.is_none() && b.clip.take_released());
    b.toggle(true);
    b.key(0x1B);
    assert!(b.clip.popup.is_none(), "Esc closes");
    assert!(b.clip.take_released() && !b.clip.take_released());
}

#[test]
fn a_flight_leaves_no_visual_on_the_bar() {
    let gfx = Gfx::new().expect("compositor");
    let theme = crate::shell::look::theme(echo_core::appearance::ThemeChoice::Dark);
    let root = gfx.compositor().CreateContainerVisual().unwrap();
    let mut data = BarData::default();
    for shot in ["shot", "files", "text"] {
        render::card(shot, &mut data).unwrap();
        let card = data.clip_card.as_ref().unwrap();
        // The second one starts where it ends.
        for from in [(900.0, 200.0), (400.0, 20.0)] {
            let flight = flight::Flight::start(&gfx, &root, card, (&theme, 1.5), from, (400.0, 20.0)).unwrap();
            assert_eq!(root.Children().unwrap().Count().unwrap(), 1);
            assert!(flight.left() > Duration::ZERO);
            flight.end(&root).unwrap();
            assert_eq!(root.Children().unwrap().Count().unwrap(), 0);
        }
    }
}

/// The mouse on the text of the card.
impl Bench {
    /// `x` DIPs from the beginning of a line of the text, or from its end when negative.
    fn on_text(&mut self, line: usize, x: f32) -> isize {
        let tree = self.popup().tree();
        let area = tree.nodes.iter().find(|n| n.role == echo_ui::Role::Text && n.rect.h > 100.0).expect("a text").rect;
        let x = if x < 0.0 { area.right() + x } else { area.x + 12.0 + x };
        self.dips(x, area.y + 12.0 + 20.0 * line as f32 + 10.0)
    }

    fn dips(&mut self, x: f32, y: f32) -> isize {
        let scale = self.popup().scale();
        ((y * scale) as isize) << 16 | ((x * scale) as isize & 0xffff)
    }

    fn drag(&mut self, from: isize, to: isize) {
        self.send(WM_LBUTTONDOWN, 1, from);
        self.send(WM_MOUSEMOVE, 1, to);
        self.send(WM_LBUTTONUP, 0, to);
    }

    fn press(&mut self, at: isize, times: usize) {
        for _ in 0..times {
            self.send(WM_LBUTTONDOWN, 1, at);
            self.send(WM_LBUTTONUP, 0, at);
        }
    }

    /// The last one of that name: a menu lies above everything.
    fn menu(&mut self, item: &str) {
        let tree = self.popup().tree();
        let at = tree.nodes.iter().rev().find(|n| n.name == item).expect("in the menu").rect.center();
        let at = self.dips(at.x, at.y);
        self.press(at, 1);
    }

    fn right_click(&mut self, at: isize) {
        self.send(WM_RBUTTONUP, 0, at);
    }

    fn selected(&mut self) -> String {
        self.popup().state.text.reader.selected().to_string()
    }

    fn done(&mut self) -> Vec<(&'static str, String)> {
        std::mem::take(&mut self.popup().done)
    }

    /// False when it is left to the search field.
    fn ctrl(&mut self, key: char) -> bool {
        let press = KeyPress { key: Key::Char(key), mods: Mods { ctrl: true, ..Default::default() } };
        let (popup, (service, _)) = self.clip.popup.as_mut().zip(self.clip.service.as_ref()).expect("open");
        let used = popup.key(press, service, None, &mut self.effects);
        self.update();
        used
    }
}

const SHOP: &str = "Осцилограф  1 82526\r\nhttps://shop.example.com/tsyfrovyi-ostsylohraf-example-abc1234x-hd?AB123456-78=&srsltid=Ab1Cd2Ef3Gh4Jk5Lm6Np7Qr8St9UVw1Xy2Za3Bc4De5Fg6Hj7Kl8Mn9Pq1R\r\n\tкінець 👍";

#[test]
fn the_clock_of_a_picture_stands_still() {
    let now = render::now();
    assert_eq!(view::time_text(now, now), "21:14");
    assert_eq!(view::time_text(now - 24 * 3_600_000, now), "25.12 21:14");
    let s = render::state("clipboard").unwrap();
    assert_eq!(s.clock, Some(now));
    assert!(
        s.rows.iter().any(|r| r.detail.starts_with("24.12 20:54")),
        "{:?}",
        s.rows.iter().map(|r| &r.detail).collect::<Vec<_>>()
    );
}

#[test]
fn the_text_is_selected_and_copied_as_it_was() {
    let mut b = Bench::new("select", true, &["one", SHOP], &[]);
    b.toggle(false);
    let link = echo_core::clip::links::find(SHOP).pop().unwrap();
    // The address takes three lines and gets no line breaks from that.
    let rows = b.popup().state.text.reader.rows().len();
    assert!(rows >= 5, "{rows}");
    let (from, to) = (b.on_text(0, -5.0), b.on_text(rows - 2, -5.0));
    b.drag(from, to);
    assert_eq!(b.selected(), format!("\r\n{}", &SHOP[link.clone()]));
    b.ctrl('C');
    assert_eq!(b.done(), [("copy", format!("\r\n{}", &SHOP[link]))]);
    assert_eq!(b.popup().state.status.as_deref(), Some("Copied"));

    // Ctrl+A is about the text while it was clicked last, and typing still searches.
    b.ctrl('A');
    assert_eq!(b.selected(), SHOP);
    b.key(0x1B);
    assert_eq!((b.selected(), b.popup().closed), (String::new(), false), "Esc lets go of the selection first");
    let at = b.on_text(0, 3.0);
    b.press(at, 2);
    assert_eq!(b.selected(), "Осцилограф");
    b.press(at, 1);
    assert_eq!(b.selected(), "Осцилограф  1 82526");
    b.press(at, 1);
    assert_eq!(b.selected(), "");
    assert!(b.popup().pasted.is_empty() && !b.popup().closed && b.done().is_empty());

    // Without a selection Ctrl+C copies the entry, by the old way.
    assert!(b.ctrl('C') && b.done().is_empty());
    b.send(WM_CHAR, 'o' as usize, 0);
    assert_eq!(b.popup().state.query.text(), "o");
    assert!(!b.ctrl('A'), "the search has it again");
    assert_eq!(b.selected(), "");
    b.key(0x08);
    b.press(at, 2);
    b.key(0x0D);
    assert!(b.clip.popup.is_none(), "Enter pastes the whole entry");
}

#[test]
fn a_click_opens_a_link_and_a_drag_selects_it() {
    let mut b = Bench::new("link", true, &["one", "file:///c:/x.exe www.a.com/x", SHOP], &[]);
    b.toggle(false);
    let url = &SHOP[echo_core::clip::links::find(SHOP).pop().unwrap()];
    let (first, last) = (b.on_text(1, 12.0), b.on_text(2, 40.0));
    for at in [first, last] {
        b.send(WM_MOUSEMOVE, 0, at);
        b.press(at, 1);
        assert_eq!(b.done(), [("open", url.to_string())]);
        assert!(!b.popup().closed && b.popup().pasted.is_empty());
        std::thread::sleep(Duration::from_millis(520));
    }
    b.press(first, 2);
    assert_eq!(b.done().len(), 1, "a double click opens once");
    assert_eq!(b.selected(), "https");
    std::thread::sleep(Duration::from_millis(520));
    b.drag(first, last);
    assert!(b.done().is_empty() && url.contains(&b.selected()) && b.selected().len() > 20);

    // The menu keeps the selection and knows the link.
    b.right_click(first);
    b.menu("Copy");
    let chosen = b.selected();
    assert_eq!(b.done(), [("copy", chosen)]);
    b.right_click(first);
    b.menu("Copy link");
    b.right_click(first);
    b.menu("Open link");
    assert_eq!(b.done(), [("copy", url.to_string()), ("open", url.to_string())]);
    let plain = b.on_text(0, 5.0);
    b.right_click(plain);
    let names: Vec<String> = b.popup().tree().nodes.iter().map(|n| n.name.clone()).collect();
    assert!(!names.iter().any(|n| n == "Open link"));
    b.menu("Select all");
    assert_eq!(b.selected(), SHOP);

    // With the keyboard, and only web and mail addresses.
    b.key(0x28);
    assert_eq!(b.selected(), "", "another entry");
    let links: Vec<_> = b
        .popup()
        .tree()
        .nodes
        .iter()
        .filter(|n| n.role == echo_ui::Role::Link)
        .map(|n| (n.id, n.name.clone()))
        .collect();
    assert_eq!(links.len(), 1);
    assert_eq!(links[0].1, "https://www.a.com/x");
    b.popup().focus(links[0].0);
    b.key(0x0D);
    assert_eq!(b.done(), [("open", "https://www.a.com/x".to_string())]);
    b.popup().open_link("file:///c:/x.exe");
    assert!(b.done().is_empty() && b.popup().pasted.is_empty());
}

#[test]
fn rows_on_the_way_to_the_card_are_not_chosen() {
    let mut b = Bench::new("way", true, &["one", "two", "three", "four"], &[]);
    b.toggle(false);
    let row = |b: &mut Bench, name: &str, dx: f32| {
        let at = b.at(name, dx);
        b.send(WM_MOUSEMOVE, 0, at);
    };
    let mut passed = false;
    'way: for _ in 0..20 {
        row(&mut b, "three, 1 min", -100.0);
        row(&mut b, "three, 1 min", -90.0);
        assert_eq!(b.chosen(), "three");
        // Down and to the right, over two other rows, onto the text.
        for (name, dx) in [("three, 1 min", -60.0), ("two, 1 min", 0.0), ("two, 1 min", 30.0), ("one, 1 min", 100.0)] {
            let started = Instant::now();
            row(&mut b, name, dx);
            let chosen = b.chosen();
            if started.elapsed() >= popup::STOPPED {
                continue 'way;
            }
            assert_eq!(chosen, "three", "{name} {dx}");
        }
        passed = true;
        break;
    }
    assert!(passed, "pointer moves across rows exceeded {:?} in all 20 attempts", popup::STOPPED);
    let text = b.on_text(4, 30.0);
    b.send(WM_MOUSEMOVE, 0, text);
    std::thread::sleep(Duration::from_millis(200));
    b.update();
    assert_eq!(b.chosen(), "three");
    // Back is not on the way there, and one that stops is meant.
    let mut passed = false;
    for _ in 0..20 {
        row(&mut b, "one, 1 min", 0.0);
        assert_eq!(b.chosen(), "one");
        let started = Instant::now();
        row(&mut b, "two, 1 min", 130.0);
        let chosen = b.chosen();
        if started.elapsed() < popup::STOPPED {
            assert_eq!(chosen, "one");
            passed = true;
            break;
        }
    }
    assert!(passed, "pointer move to row exceeded {:?} in all 20 attempts", popup::STOPPED);
    std::thread::sleep(Duration::from_millis(200));
    b.update();
    assert_eq!(b.chosen(), "two");

    // A selection may go over the list and end there.
    let from = b.on_text(0, 20.0);
    let over = b.at("four, 1 min", 0.0);
    b.send(WM_LBUTTONDOWN, 1, from);
    b.send(WM_MOUSEMOVE, 1, over);
    let one = b.at("one, 1 min", 0.0);
    b.send(WM_MOUSEMOVE, 1, one);
    b.send(WM_LBUTTONUP, 0, one);
    let text = b.selected();
    assert!(b.chosen() == "two" && "two".starts_with(&text) && !text.is_empty(), "{text}");
    row(&mut b, "one, 1 min", 6.0);
    assert_eq!(b.selected(), text);
    assert!(b.popup().pasted.is_empty());
    b.send(WM_MOUSEMOVE, 0, over);
    assert_eq!((b.chosen(), b.selected()), ("four".to_string(), String::new()));
}

/// A drop that carries a text.
struct Words(String);
impl Source for Words {
    fn has(&self, f: Format) -> bool {
        f == Format::Text
    }
    fn bytes(&self, f: Format, _: usize) -> Option<Vec<u8>> {
        self.has(f).then(|| self.0.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect())
    }
}

#[test]
fn a_long_text_comes_whole_and_scrolls() {
    let mut b = Bench::new("long", false, &[], &[]);
    let line = "рядок із https://a.com/x і словами, досить довгий, щоб перенестися на другий\n";
    let text = line.repeat(400_000 / line.len());
    b.clip.service().1.put(Box::new(Words(text.clone())), Vec::new(), "Notepad".into());
    b.wait("the text", |c| c.shelf_count() == 1);
    b.toggle(true);
    b.wait("all of it", |c| c.popup.as_ref().is_some_and(|p| !p.state.text.reader.is_partial()));
    b.update();
    assert_eq!(b.popup().state.text.reader.text(), text);
    let at = b.on_text(0, 1.0);
    b.send(WM_MOUSEMOVE, 0, at);
    b.send(WM_MOUSEWHEEL, ((-120i32) << 16) as u32 as usize, 0);
    assert_eq!((b.popup().state.text.offset, b.popup().state.offset), (60.0, 0.0));

    // Pulled below the edge it goes on by itself, without the pointer moving.
    b.send(WM_LBUTTONDOWN, 1, at);
    let below = b.on_text(24, 100.0);
    b.send(WM_MOUSEMOVE, 1, below);
    let (from, length) = (b.popup().state.text.offset, b.selected().len());
    assert!(b.clip.next_wake(Duration::ZERO).unwrap() < Duration::from_millis(50));
    let start = Instant::now();
    for _ in 0..20 {
        std::thread::sleep(Duration::from_millis(5));
        b.update();
    }
    println!("20 frames with 5 ms between them: {:?}", start.elapsed());
    assert!(b.popup().state.text.offset > from + 20.0 && b.selected().len() > length);
    b.send(WM_LBUTTONUP, 0, below);
    assert!(!b.popup().state.text.is_pulled());
    b.ctrl('A');
    b.ctrl('C');
    assert_eq!(b.done(), [("copy", text)]);
}

#[test]
fn a_new_entry_does_not_take_the_shown_one_away() {
    use echo_core::clip::{hash_of, Body, List, New, HISTORY};
    let mut lists = echo_platform::clip::Lists { on: true, ..Default::default() };
    let add = |list: &mut List, n: usize| {
        let text = format!("text {n}");
        let hash = hash_of("text", text.as_bytes());
        let id = list.reserve_id();
        let body = Body::Text { text, more: false };
        list.add(id, New { body, hash, at: n as i64, source: String::new(), bytes: 9, rich: false }, &HISTORY);
    };
    (0..30).for_each(|n| add(&mut lists.history, n));
    let mut s = State::default();
    s.refresh(&lists, 100);
    let y = |s: &State| {
        s.selection.current.and_then(|k| s.rows.iter().position(|r| r.key == k)).unwrap() as f32 * s.line_h() - s.offset
    };
    // In the middle of the list everything stays where it was.
    s.selection.only(s.rows[12].key);
    s.offset = 10.5 * s.line_h();
    s.refresh(&lists, 100);
    s.text.reader.select_all();
    let before = y(&s);
    add(&mut lists.history, 30);
    s.refresh(&lists, 100);
    assert_eq!((y(&s), s.text.reader.selected(), s.rows[0].title.as_str()), (before, "text 17", "text 30"));
    // At the top the new one shows, and the last row in sight stays in sight.
    s.offset = 0.0;
    let last = (s.lay().list.h / s.line_h()) as usize - 1;
    s.selection.only(s.rows[last].key);
    s.refresh(&lists, 100);
    add(&mut lists.history, 31);
    s.refresh(&lists, 100);
    assert!(s.offset > 0.0 && y(&s) + s.line_h() <= s.lay().list.h + 0.1);
}

#[test]
fn the_window_says_once_where_a_history_that_came_on_by_itself_is_turned_off() {
    use echo_core::clip::intro;
    let mut b = Bench::new("hint", true, &["old"], &["dropped"]);
    let mut settings = Settings::default();
    intro::begin(&mut settings);
    b.clip.apply(&settings);
    // The shelf's button is not about the history.
    b.toggle(true);
    assert!(b.popup().state.hint.is_none() && b.effects.is_empty());
    b.clip.close();
    b.toggle(false);
    let hint = b.popup().state.hint.clone().expect("a hint");
    assert!(hint.contains("turn it off in Settings"), "{hint}");
    assert_eq!(std::mem::take(&mut b.effects), [Effect::Hinted]);
    b.at("Settings", 0.0);
    b.clip.close();
    b.toggle(false);
    assert!(b.popup().state.hint.is_none(), "once");
    b.clip.close();
    // Told and stored; and nothing for a history that is off.
    intro::chosen(&mut settings);
    settings.clipboard_history_intro = intro::DONE.into();
    b.clip.apply(&settings);
    b.toggle(false);
    assert!(b.popup().state.hint.is_none() && b.effects.is_empty());
}
