use super::*;
use std::cell::Cell;
use std::rc::Rc;

struct MonoMeasure {
    char_w: f32,
    line_h: f32,
    calls: Rc<Cell<usize>>,
}

impl MonoMeasure {
    fn new(char_w: f32, line_h: f32) -> Self {
        Self { char_w, line_h, calls: Rc::new(Cell::new(0)) }
    }

    fn calls(&self) -> usize {
        self.calls.get()
    }

    fn reset_calls(&self) {
        self.calls.set(0);
    }
}

impl TextMeasure for MonoMeasure {
    fn measure_width(&mut self, text: &str) -> f32 {
        self.calls.set(self.calls.get() + 1);
        text.chars().count() as f32 * self.char_w
    }

    fn line_height(&mut self) -> f32 {
        self.line_h
    }
}

#[test]
fn basic_insert_paste_copy_cut_and_newlines() {
    let mut ed = Editor::new();
    assert!(ed.is_empty());
    assert_eq!(ed.line_count(), 1);

    assert_eq!(ed.insert("hello"), Changed::Text);
    assert_eq!(ed.insert(" world"), Changed::Text);
    assert_eq!(ed.text(), "hello world");
    assert_eq!(ed.caret(), Pos::new(0, 11));

    ed.paste("\r\nПривіт\rЕхо\u{2028}!");
    assert_eq!(ed.line_count(), 4);
    assert_eq!(ed.line_text(0), "hello world");
    assert_eq!(ed.line_text(1), "Привіт");
    assert_eq!(ed.line_text(2), "Ехо");
    assert_eq!(ed.line_text(3), "!");
    assert_eq!(ed.caret(), Pos::new(3, 1));

    ed.set_selection(Pos::new(1, 0), Pos::new(2, 3));
    assert_eq!(ed.copy(), "Привіт\nЕхо");
    let (cut, ch) = ed.cut();
    assert_eq!(cut, "Привіт\nЕхо");
    assert_eq!(ch, Changed::Text);
    assert_eq!(ed.text(), "hello world\n\n!");
}

#[test]
fn strips_control_chars_keeps_tab_and_enforces_max_len() {
    let mut ed = Editor::new();
    ed.set_max_len(Some(6));
    ed.paste("a\x00\tb\ncd\x1f");
    assert_eq!(ed.text(), "a\tb\ncd");
    assert_eq!(ed.total_chars(), 6);

    assert_eq!(ed.insert("xyz"), Changed::None);
    assert_eq!(ed.text(), "a\tb\ncd");

    // Replacing a selection frees capacity first.
    ed.set_selection(Pos::new(0, 0), Pos::new(0, 2));
    assert_eq!(ed.insert("12345"), Changed::Text);
    assert_eq!(ed.text(), "12b\ncd");
}

#[test]
fn grapheme_aware_moves_and_deletions_for_emoji_and_cyrillic() {
    let family = "👨\u{200d}👩\u{200d}👧\u{200d}👦";
    let flags = "🇺🇸🇺🇦";
    let accented = "e\u{0301}";
    let mut ed = Editor::from_text(&format!("а{family}{flags}{accented}б"));

    let end = ed.caret();
    assert_eq!(end.col, 1 + 7 + 4 + 2 + 1);

    ed.left(false); // before 'б'
    assert_eq!(ed.caret(), Pos::new(0, 14));
    ed.left(false); // before e\u{0301}
    assert_eq!(ed.caret(), Pos::new(0, 12));
    ed.left(false); // before 🇺🇦
    assert_eq!(ed.caret(), Pos::new(0, 10));
    ed.left(false); // before 🇺🇸
    assert_eq!(ed.caret(), Pos::new(0, 8));
    ed.left(false); // before family ZWJ
    assert_eq!(ed.caret(), Pos::new(0, 1));
    ed.left(false); // before 'а'
    assert_eq!(ed.caret(), Pos::new(0, 0));

    // Snapping inside a grapheme cluster lands on its start.
    ed.set_selection(Pos::new(0, 4), Pos::new(0, 4));
    assert_eq!(ed.caret(), Pos::new(0, 1));

    ed.right(false); // past family ZWJ
    assert_eq!(ed.caret(), Pos::new(0, 8));
    ed.delete(); // deletes entire 🇺🇸 flag
    assert_eq!(ed.text(), format!("а{family}🇺🇦{accented}б"));
    ed.backspace(); // deletes entire family ZWJ
    assert_eq!(ed.text(), format!("а🇺🇦{accented}б"));
}

#[test]
fn word_moves_and_double_triple_click_ranges() {
    let mut ed = Editor::from_text("Привіт, world!\n  другий рядок");
    ed.doc_start(false);

    ed.word_right(false);
    assert_eq!(ed.caret(), Pos::new(0, 8)); // start of "world"
    ed.word_right(false);
    assert_eq!(ed.caret(), Pos::new(0, 14)); // end of line 0
    ed.word_right(false);
    assert_eq!(ed.caret(), Pos::new(1, 0)); // start of line 1
    ed.word_right(false);
    assert_eq!(ed.caret(), Pos::new(1, 2)); // start of "другий"

    ed.word_left(false);
    assert_eq!(ed.caret(), Pos::new(1, 0));
    ed.word_left(false);
    assert_eq!(ed.caret(), Pos::new(0, 14));
    ed.word_left(false);
    assert_eq!(ed.caret(), Pos::new(0, 8));

    assert_eq!(ed.word_range_at(Pos::new(0, 3)), Pos::new(0, 0)..Pos::new(0, 6));
    assert_eq!(ed.word_range_at(Pos::new(1, 10)), Pos::new(1, 9)..Pos::new(1, 14));
    assert_eq!(ed.line_range(0), Pos::new(0, 0)..Pos::new(1, 0));
    assert_eq!(ed.line_range(1), Pos::new(1, 0)..Pos::new(1, 14));
}

#[test]
fn soft_wrap_home_end_and_preferred_x_vertical_moves() {
    let mut ed = Editor::from_text("hello world test\n\nabcdefghij");
    let mut m = MonoMeasure::new(10.0, 20.0);
    let mut layout = WrapLayout::new();
    // Width 100 px = 10 chars per visual row.
    // Line 0 wraps into: "hello " (0..6), "world test" (6..16)
    // Line 1: "" (0..0)
    // Line 2: "abcdefghij" (0..10)
    layout.sync(&ed, 100.0, &mut m);
    assert_eq!(layout.total_rows(), 4);

    // Start inside row 0 ("hello "), press End -> stays at end of row 0 via upstream affinity.
    ed.set_selection(Pos::new(0, 2), Pos::new(0, 2));
    ed.end_visual(&layout, false);
    assert_eq!(ed.caret(), Pos::new(0, 6));
    assert!(ed.affinity_upstream());
    assert_eq!(layout.visual_row_for_pos(ed.caret(), ed.affinity_upstream()), 0);

    // Home from upstream end of row 0 returns to start of row 0.
    ed.home_visual(&layout, false);
    assert_eq!(ed.caret(), Pos::new(0, 0));
    assert!(!ed.affinity_upstream());

    // Move to row 1 ("world test", col 11 -> x = 50 on row 1), then move Down across blank line to line 2.
    ed.set_selection(Pos::new(0, 11), Pos::new(0, 11));
    ed.move_down(&layout, false, &mut m);
    assert_eq!(ed.caret(), Pos::new(1, 0));
    assert_eq!(ed.preferred_x(), Some(50.0));

    ed.move_down(&layout, false, &mut m);
    assert_eq!(ed.caret(), Pos::new(2, 5));
    assert_eq!(ed.preferred_x(), Some(50.0));

    // Horizontal move resets preferred_x.
    ed.left(false);
    assert_eq!(ed.caret(), Pos::new(2, 4));
    assert_eq!(ed.preferred_x(), None);

    // PageUp by 2 rows from row 3 lands on row 1 at x = 40 -> col 10.
    ed.page_up(&layout, 2, false, &mut m);
    assert_eq!(ed.caret(), Pos::new(0, 10));
}

#[test]
fn soft_wrap_breaks_long_words_preserving_emoji_clusters_and_tiny_width() {
    let flags = "🇺🇸🇺🇦🇺🇸";
    let ed = Editor::from_text(&format!("Привіт {flags}"));
    let mut m = MonoMeasure::new(10.0, 20.0);
    let mut layout = WrapLayout::new();
    // Width 50 -> 5 chars. "Привіт" (6 chars) splits at grapheme boundary into 5 + 1? Wait: "Приві" (5), "т " (2), flags...
    layout.sync(&ed, 50.0, &mut m);
    assert!(layout.total_rows() >= 3);
    for r in 0..layout.total_rows() {
        let info = layout.row_info(r).expect("row");
        let s = &ed.line_text(info.line)[info.start_byte..info.end_byte];
        assert!(!s.is_empty());
        // No partial flag scalar in any visual slice.
        assert_eq!(s.chars().filter(|&c| ('\u{1F1E6}'..='\u{1F1FF}').contains(&c)).count() % 2, 0);
    }

    // Width 0 must terminate cleanly without panic.
    layout.sync(&ed, 0.0, &mut m);
    assert!(layout.total_rows() >= 1);
}

#[test]
fn undo_redo_grouping_and_isolation() {
    let mut ed = Editor::new();
    ed.insert("a");
    ed.insert("b");
    ed.insert("c");
    ed.insert("\n");
    ed.insert("d");
    ed.insert("e");
    assert_eq!(ed.text(), "abc\nde");

    ed.undo();
    assert_eq!(ed.text(), "abc\n");
    ed.undo();
    assert_eq!(ed.text(), "abc");
    ed.undo();
    assert_eq!(ed.text(), "");
    assert!(!ed.can_undo());

    ed.redo();
    assert_eq!(ed.text(), "abc");
    ed.paste("XYZ");
    assert!(!ed.can_redo());
    assert_eq!(ed.text(), "abcXYZ");

    // Paste is isolated from prior typing.
    ed.undo();
    assert_eq!(ed.text(), "abc");

    // Consecutive backspaces group together.
    ed.backspace();
    ed.backspace();
    assert_eq!(ed.text(), "a");
    ed.undo();
    assert_eq!(ed.text(), "abc");
}

#[test]
fn ime_composition_overlay_and_cancel_on_undo() {
    let mut ed = Editor::from_text("hi ");
    ed.set_composition("nihao", 2);
    assert!(ed.is_composing());
    assert_eq!(ed.display_line(0), "hi nihao");
    assert_eq!(ed.composition_range(), Some(Pos::new(0, 3)..Pos::new(0, 8)));
    assert_eq!(ed.composition_cursor(), Some(Pos::new(0, 5)));
    assert_eq!(ed.text(), "hi ");

    // Undo during composition cancels preedit without altering committed text.
    assert_eq!(ed.undo(), Changed::Text);
    assert!(!ed.is_composing());
    assert_eq!(ed.text(), "hi ");

    ed.set_composition("ni", 2);
    assert_eq!(ed.commit_composition("你好"), Changed::Text);
    assert!(!ed.is_composing());
    assert_eq!(ed.text(), "hi 你好");
}

#[test]
fn large_100k_line_paste_and_incremental_wrap_is_linear() {
    let mut big = String::with_capacity(100_000 * 14);
    for i in 0..100_000 {
        if i > 0 {
            big.push('\n');
        }
        big.push_str("line content");
    }

    let mut ed = Editor::new();
    ed.paste(&big);
    assert_eq!(ed.line_count(), 100_000);
    assert_eq!(ed.caret(), Pos::new(99_999, 12));

    let mut m = MonoMeasure::new(8.0, 18.0);
    let mut layout = WrapLayout::new();
    layout.sync(&ed, 400.0, &mut m);
    assert_eq!(layout.total_rows(), 100_000);
    // Short lines fit in 1 measure_width call each (linear, never per-char).
    assert_eq!(m.calls(), 100_000);

    // Editing a single char in the middle re-wraps only that 1 line.
    m.reset_calls();
    ed.set_selection(Pos::new(50_000, 4), Pos::new(50_000, 4));
    ed.insert("!");
    layout.sync(&ed, 400.0, &mut m);
    assert_eq!(m.calls(), 1);

    // Splitting a line re-wraps only the 2 affected lines.
    m.reset_calls();
    ed.insert("\n");
    layout.sync(&ed, 400.0, &mut m);
    assert_eq!(ed.line_count(), 100_001);
    assert_eq!(m.calls(), 2);

    // Undo restores 100k lines and re-wraps only the merged line.
    m.reset_calls();
    ed.undo();
    layout.sync(&ed, 400.0, &mut m);
    assert_eq!(ed.line_count(), 100_000);
    assert_eq!(m.calls(), 1);
}
