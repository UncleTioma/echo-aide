use super::list::Limits;
use super::*;

const SMALL: Limits = Limits { entries: 3, bytes: 100, pinned: 2 };

fn text(t: &str, at: i64) -> New {
    New {
        body: Body::Text { text: t.into(), more: false },
        hash: hash_of("text", t.as_bytes()),
        at,
        source: "Editor".into(),
        bytes: t.len() as u64,
        rich: false,
    }
}

fn add(l: &mut List, t: &str, at: i64) -> (u64, Vec<u64>) {
    let id = l.reserve_id();
    let gone = l.add(id, text(t, at), &SMALL);
    (id, gone.into_iter().map(|e| e.id).collect())
}

fn ids(l: &List) -> Vec<u64> {
    l.entries.iter().map(|e| e.id).collect()
}

#[test]
fn newest_first_and_a_repeated_copy_moves_up() {
    let mut l = List::default();
    let (a, _) = add(&mut l, "a", 1);
    let (b, _) = add(&mut l, "b", 2);
    assert_eq!(ids(&l), [b, a]);
    let again = l.by_hash(hash_of("text", b"a")).unwrap();
    assert_eq!(again, a);
    l.bump(again, 3, "Browser");
    assert_eq!(ids(&l), [a, b]);
    assert_eq!((l.entries[0].at, l.entries[0].source.as_str()), (3, "Browser"));
    assert_ne!(hash_of("text", b"a"), hash_of("image", b"a"));
}

#[test]
fn the_oldest_unpinned_make_room_by_number_and_by_bytes() {
    let mut l = List::default();
    let (a, _) = add(&mut l, "a", 1);
    let (b, _) = add(&mut l, "b", 2);
    let (c, _) = add(&mut l, "c", 3);
    assert!(l.pin(a, true, &SMALL));
    let (d, gone) = add(&mut l, "d", 4);
    assert_eq!((gone, ids(&l)), (vec![b], vec![d, c, a]));
    let (e, gone) = add(&mut l, &"x".repeat(99), 5);
    assert_eq!((gone, ids(&l)), (vec![c, d], vec![e, a]));
    // One that is alone too big still stays: it was asked for last.
    let (f, gone) = add(&mut l, &"y".repeat(500), 6);
    assert_eq!((gone, ids(&l)), (vec![e], vec![f, a]));
}

#[test]
fn pins_are_limited_so_new_copies_always_have_room() {
    let mut l = List::default();
    let made: Vec<u64> = (0..3).map(|i| add(&mut l, &format!("{i}"), i).0).collect();
    assert!(l.pin(made[0], true, &SMALL) && l.pin(made[1], true, &SMALL));
    assert!(!l.pin(made[2], true, &SMALL));
    assert!(l.pin(made[0], false, &SMALL) && l.pin(made[2], true, &SMALL));
    let gone: Vec<u64> = l.clear(&[]).into_iter().map(|e| e.id).collect();
    assert_eq!(gone, [made[0]]);
    assert_eq!(l.entries.len(), 2);
}

#[test]
fn entries_expire_on_time_and_pinned_ones_never() {
    let mut l = List::default();
    let (a, _) = add(&mut l, "a", 1000);
    let (b, _) = add(&mut l, "b", 2000);
    let (c, _) = add(&mut l, "c", 9_000_000);
    l.pin(b, true, &SMALL);
    assert_eq!(l.next_expiry(500), Some(1500));
    assert!(l.expire(1499, 500).is_empty());
    assert_eq!(l.expire(1500, 500).iter().map(|e| e.id).collect::<Vec<_>>(), [a]);
    // `c` was copied before the clock was set back.
    assert_eq!(l.next_expiry(500), Some(1999));
    assert_eq!(ids(&l), [c, b]);
    assert!(l.expire(2000, 500).iter().all(|e| e.id == c));
    assert_eq!((ids(&l), l.next_expiry(500)), (vec![b], None));
    assert_eq!(keep_ms("8h") * 3, keep_ms("1d"));
    assert_eq!(keep_ms("nonsense"), keep_ms("1d"));
}

#[test]
fn a_file_round_trips_and_a_damaged_one_gives_nothing() {
    let mut l = List::default();
    add(&mut l, "секрет 🙂", 1);
    let bytes = l.to_bytes();
    let mut back = List::from_bytes(&bytes).unwrap();
    assert!(back.entries == l.entries);
    // Ids are not used again: files on disk are named after them.
    assert_eq!(back.reserve_id(), l.reserve_id());
    assert!(List::from_bytes(&bytes[..bytes.len() - 1]).is_none());
    assert!(List::from_bytes(b"").is_none());
    assert!(List::from_bytes(br#"{"version":9,"next_id":1,"entries":[]}"#).is_none());
}

#[test]
fn search_takes_all_words_in_text_names_and_source() {
    let mut l = List::default();
    let (a, _) = add(&mut l, "Привіт світе", 1);
    let id = l.reserve_id();
    let files = Body::Files(vec![FileRef { path: r"D:\docs\Report final.pdf".into(), dir: false, owned: false }]);
    l.add(id, New { body: files, hash: 7, at: 2, source: "Explorer".into(), bytes: 0, rich: false }, &SMALL);
    let search = |query: &str, filter| {
        let shelf = List::default();
        let mut items = merged::merge(Some(&l), &shelf);
        merged::search(&mut items, query, filter);
        items.iter().map(|i| i.entry.id).collect::<Vec<_>>()
    };
    assert_eq!(search("", Filter::All), [id, a]);
    assert_eq!(search("СВІТЕ прив", Filter::All), [a]);
    assert_eq!(search("editor", Filter::All), [a]);
    assert_eq!(search("report explorer", Filter::All), [id]);
    assert!(search("report привіт", Filter::All).is_empty());
    assert_eq!(search("", Filter::Files), [id]);
    assert_eq!(search("", Filter::Texts), [a]);
    assert!(search("", Filter::Pictures).is_empty() && search("", Filter::Shelf).is_empty());
}

#[test]
fn kinds_of_text() {
    let kind = |t: &str| {
        Entry {
            id: 1,
            body: text(t, 0).body,
            hash: 0,
            at: 0,
            source: String::new(),
            pinned: false,
            bytes: 0,
            rich: false,
        }
        .kind()
    };
    assert_eq!(kind(" https://example.com/a?b=1 \n"), Kind::Link);
    assert_eq!(kind("HTTP://x"), Kind::Link);
    assert_eq!(kind("https://"), Kind::Text);
    assert_eq!(kind("see https://example.com"), Kind::Text);
    assert_eq!(kind("ййййй"), Kind::Text);
    assert_eq!(kind("#1a2B3c"), Kind::Color(0x1a2b3c));
    assert_eq!(kind("#fa0"), Kind::Color(0xffaa00));
    assert_eq!(kind("#12345"), Kind::Text);
    assert_eq!(kind("#ééé"), Kind::Text);
}

#[test]
fn private_marks() {
    let none = Marks::default();
    assert!(!none.private());
    assert!(Marks { exclude: true, ..none }.private());
    assert!(Marks { viewer_ignore: true, ..none }.private());
    assert!(Marks { can_include: Some(Some(0)), ..none }.private());
    assert!(!Marks { can_include: Some(Some(1)), ..none }.private());
    // Unreadable: rather nothing than a secret.
    assert!(Marks { can_include: Some(None), ..none }.private());
}

#[test]
fn debug_output_never_holds_content() {
    let mut l = List::default();
    add(&mut l, "hunter2", 1);
    let e = &l.entries[0];
    assert!(!format!("{e:?} {:?}", e.body).contains("hunter2"));
}

#[test]
fn a_full_shelf_refuses_and_keeps_what_it_has() {
    let mut l = List::default();
    for i in 0..3 {
        let id = l.reserve_id();
        assert_eq!(l.put(id, text("x", i), &SMALL), Ok(()));
    }
    let id = l.reserve_id();
    assert_eq!(l.put(id, text("x", 9), &SMALL), Err(Full));
    assert_eq!(l.entries.len(), 3);
    l.remove(&[1, 2]);
    assert_eq!(l.put(id, text(&"x".repeat(100), 9), &SMALL), Err(Full));
    assert_eq!(l.put(id, text("x", 9), &SMALL), Ok(()));
}

#[test]
fn several_rows_are_selected_with_ctrl_and_shift() {
    let shown = [5, 4, 3, 2, 1];
    let mut s = Selection::default();
    s.retain(&shown, 0);
    assert_eq!((s.current, s.ids(&shown)), (Some(5), vec![5]));
    s.only(4);
    s.extend(2, &shown);
    assert_eq!((s.current, s.ids(&shown)), (Some(2), vec![4, 3, 2]));
    s.extend(5, &shown);
    assert_eq!(s.ids(&shown), [5, 4]);
    s.toggle(1);
    assert_eq!(s.ids(&shown), [5, 4, 1]);
    s.toggle(1);
    s.toggle(5);
    // The last one cannot be taken away with Ctrl.
    s.toggle(4);
    assert_eq!((s.len(), s.current), (1, Some(4)));
    // The removed row's place is taken by the next one.
    s.retain(&[5, 3, 2, 1], 1);
    assert_eq!(s.current, Some(3));
    s.retain(&[], 0);
    assert!(s.is_empty() && s.current.is_none());
}

#[test]
fn names_from_other_programs_cannot_leave_our_folder() {
    assert_eq!(safe_file_name(r"..\..\evil.exe"), "evil.exe");
    assert_eq!(safe_file_name("a/b/.."), "file");
    assert_eq!(safe_file_name("re: hello?.eml"), "re_ hello_.eml");
    assert_eq!(safe_file_name("nul.txt"), "_nul.txt");
    assert_eq!(safe_file_name("звіт.docx"), "звіт.docx");
    let temp = Path::new(r"C:\Users\a\AppData\Local\Temp\");
    assert!(is_temporary(Path::new(r"c:\users\A\appdata\local\temp\7z1\x.txt"), temp));
    assert!(!is_temporary(Path::new(r"C:\Users\a\AppData\Local\Temporary\x"), temp));
    assert!(!is_temporary(temp, temp));
}

#[test]
fn rows_show_the_first_lines_that_have_something() {
    assert_eq!(preview_lines("\n\n  a \t b\r\n\nc\nd\ne", 3), ["a b", "c", "d"]);
    let long = "ж".repeat(HEAD_BYTES);
    assert!(head(&long).len() <= HEAD_BYTES && head(&long).len() > HEAD_BYTES - 2);
}

#[test]
fn a_burst_is_read_once_and_not_put_off_forever() {
    assert_eq!((settle_ms(0), settle_ms(300), settle_ms(470), settle_ms(9000)), (60, 60, 30, 1));
}

#[test]
fn a_list_read_late_takes_in_what_came_meanwhile() {
    let mut old = List::default();
    let (a, _) = add(&mut old, "a", 1);
    let (b, _) = add(&mut old, "b", 2);
    let mut newer = List::starting_at(1000);
    let (again, _) = add(&mut newer, "a", 5);
    let (c, _) = add(&mut newer, "c", 6);
    let gone = old.absorb(newer, &HISTORY);
    assert_eq!(gone.iter().map(|e| e.id).collect::<Vec<_>>(), [again], "the same text stays one entry");
    assert_eq!(ids(&old), [c, a, b]);
    assert!(old.reserve_id() > c);
}

#[test]
fn both_lists_show_as_one_without_doubles() {
    let (mut history, mut shelf) = (List::default(), List::default());
    for (t, at) in [("old", 1), ("both", 2), ("new", 6)] {
        add(&mut history, t, at);
    }
    // Ids of the two lists meet: they say nothing about each other.
    for (t, at) in [("dropped", 4), ("both", 5)] {
        let id = shelf.reserve_id();
        shelf.put(id, text(t, at), &SMALL).unwrap();
    }
    let shown = |history: Option<&List>, shelf: &List, filter| {
        let mut items = merged::merge(history, shelf);
        merged::search(&mut items, "", filter);
        items.iter().map(|i| (i.entry.title(), i.place.history.is_some(), i.place.shelf.is_some())).collect::<Vec<_>>()
    };
    let item = |t: &str, history, shelf| (t.to_string(), history, shelf);
    let all =
        [item("new", true, false), item("both", true, true), item("dropped", false, true), item("old", true, false)];
    assert_eq!(shown(Some(&history), &shelf, Filter::All), all);
    assert_eq!(shown(Some(&history), &shelf, Filter::Shelf), all[1..3]);
    assert_eq!(shown(None, &shelf, Filter::All), [item("both", false, true), item("dropped", false, true)]);
    // Pinned in either list is pinned, and those come first.
    history.pin(1, true, &SMALL);
    shelf.pin(1, true, &SMALL);
    let titles: Vec<_> = shown(Some(&history), &shelf, Filter::All).into_iter().map(|i| i.0).collect();
    assert_eq!(titles, ["dropped", "old", "new", "both"]);
    // "Clear" leaves the pinned one and the one on the shelf.
    let kept: Vec<u128> = shelf.entries.iter().map(|e| e.hash).collect();
    assert_eq!(history.clear(&kept).len(), 1);
    assert_eq!(history.entries.len(), 2);
}

#[test]
fn the_filters_go_round() {
    let mut f = Filter::All;
    for _ in Filter::ALL {
        assert_eq!(f.next(false).next(true), f);
        f = f.next(false);
    }
    assert_eq!((f, f.next(true)), (Filter::All, Filter::Shelf));
}
