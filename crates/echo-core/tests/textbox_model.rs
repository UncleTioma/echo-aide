use echo_core::textbox::{char_to_byte, char_to_utf16, utf16_to_char, Changed, TextBox};

#[test]
fn cyrillic_moves_and_deletes_use_scalars() {
    let mut model = TextBox::from_text("Привіт, світе");
    assert_eq!(model.caret(), 13);
    for expected in (0..13).rev() {
        assert_eq!(model.left(false), Changed::Caret);
        assert_eq!(model.caret(), expected);
    }
    assert_eq!(model.left(false), Changed::None);
    for expected in 1..=13 {
        assert_eq!(model.right(false), Changed::Caret);
        assert_eq!(model.caret(), expected);
    }
    assert_eq!(model.right(false), Changed::None);
    assert_eq!(model.backspace(), Changed::Text);
    assert_eq!(model.text(), "Привіт, світ");
    model.home(false);
    assert_eq!(model.delete(), Changed::Text);
    assert_eq!(model.text(), "ривіт, світ");
    model.set_selection(2, 4);
    model.delete();
    assert_eq!(model.text(), "рит, світ");
}

#[test]
fn emoji_and_combining_marks_are_individual_scalars() {
    let mut model = TextBox::from_text("a😀e\u{301}б");
    assert_eq!(model.caret(), 5);
    model.left(false);
    model.backspace();
    assert_eq!(model.text(), "a😀eб");
    model.set_selection(1, 1);
    model.delete();
    assert_eq!(model.text(), "aeб");
    model.undo();
    assert_eq!(model.text(), "a😀eб");
    model.backspace();
    assert_eq!(model.text(), "😀eб");
}

#[test]
fn mixed_word_stops_are_documented() {
    // Right skips a word and following separators: hello-|світ |42|.
    // Left skips preceding separators and word: |hello-|світ |42.
    let mut model = TextBox::from_text("hello-світ 42");
    model.home(false);
    for expected in [6, 11, 13, 13] {
        model.word_right(false);
        assert_eq!(model.caret(), expected);
    }
    for expected in [11, 6, 0, 0] {
        model.word_left(false);
        assert_eq!(model.caret(), expected);
    }
    model.set_selection(5, 5);
    model.word_right(false);
    assert_eq!(model.caret(), 6);
    model.set_selection(10, 10);
    model.word_left(false);
    assert_eq!(model.caret(), 6);
}

#[test]
fn word_deletes_share_navigation_boundaries() {
    let mut model = TextBox::from_text("hello-світ 42");
    for expected in ["hello-світ ", "hello-", "", ""] {
        model.delete_word_left();
        assert_eq!(model.text(), expected);
    }
    let mut model = TextBox::from_text("hello-світ 42");
    model.home(false);
    for expected in ["світ 42", "42", "", ""] {
        model.delete_word_right();
        assert_eq!(model.text(), expected);
    }
}

#[test]
fn selection_extends_crosses_anchor_and_collapses() {
    let mut model = TextBox::from_text("аб😀г");
    model.set_selection(2, 2);
    model.left(true);
    assert_eq!((model.anchor(), model.caret(), model.selection()), (2, 1, 1..2));
    model.right(true);
    model.right(true);
    assert_eq!((model.anchor(), model.caret(), model.selection()), (2, 3, 2..3));
    model.left(false);
    assert_eq!((model.anchor(), model.caret()), (2, 2));
    model.set_selection(3, 1);
    model.right(false);
    assert_eq!((model.anchor(), model.caret()), (3, 3));
    model.home(true);
    assert_eq!(model.selection(), 0..3);
    model.end(true);
    assert_eq!((model.anchor(), model.caret()), (3, 4));
    model.select_all();
    assert_eq!(model.copy(), "аб😀г");
    model.insert("Ї");
    assert_eq!((model.text(), model.caret(), model.anchor()), ("Ї", 1, 1));
    model.undo();
    assert_eq!((model.anchor(), model.caret()), (0, 4));
}

#[test]
fn word_moves_can_extend_selection() {
    let mut model = TextBox::from_text("hello-світ 42");
    model.word_left(true);
    assert_eq!((model.anchor(), model.caret()), (13, 11));
    model.word_left(true);
    assert_eq!(model.selection(), 6..13);
    model.word_right(true);
    assert_eq!(model.selection(), 11..13);
}

#[test]
fn all_delete_commands_prioritize_selection() {
    let actions: [fn(&mut TextBox) -> Changed; 4] =
        [TextBox::backspace, TextBox::delete, TextBox::delete_word_left, TextBox::delete_word_right];
    for action in actions {
        let mut model = TextBox::from_text("ab😀cd");
        model.set_selection(4, 1);
        assert_eq!(action(&mut model), Changed::Text);
        assert_eq!((model.text(), model.caret(), model.anchor()), ("ad", 1, 1));
        model.undo();
        assert_eq!((model.text(), model.anchor(), model.caret()), ("ab😀cd", 4, 1));
    }
}

#[test]
fn clipboard_is_plain_data_and_cut_is_undoable() {
    let mut model = TextBox::from_text("Привіт😀");
    model.set_selection(7, 6);
    assert_eq!(model.copy(), "😀");
    assert_eq!(model.cut(), ("😀".to_owned(), Changed::Text));
    assert_eq!(model.text(), "Привіт");
    assert_eq!(model.cut(), (String::new(), Changed::None));
    model.undo();
    assert_eq!(model.copy(), "😀");
    model.paste("світ");
    assert_eq!(model.text(), "Привітсвіт");
}

#[test]
fn typed_characters_coalesce_and_redo_restores_them() {
    let mut model = TextBox::new();
    for ch in ["a", "b", "c"] {
        assert_eq!(model.insert(ch), Changed::Text);
    }
    assert_eq!(model.undo(), Changed::Text);
    assert_eq!(model.text(), "");
    assert_eq!(model.undo(), Changed::None);
    assert_eq!(model.redo(), Changed::Text);
    assert_eq!((model.text(), model.caret()), ("abc", 3));
    assert_eq!(model.redo(), Changed::None);
}

#[test]
fn move_even_at_boundary_breaks_typing_group() {
    let mut model = TextBox::new();
    model.insert("a");
    assert_eq!(model.end(false), Changed::None);
    model.insert("b");
    model.undo();
    assert_eq!(model.text(), "a");
    model.undo();
    assert_eq!(model.text(), "");
}

#[test]
fn delete_and_paste_isolate_adjacent_typing() {
    let mut model = TextBox::new();
    model.insert("abc");
    model.backspace();
    model.insert("d");
    model.paste("😀EF");
    model.insert("g");
    for expected in ["abd😀EF", "abd", "ab", "abc", ""] {
        assert_eq!(model.undo(), Changed::Text);
        assert_eq!(model.text(), expected);
    }
    assert_eq!(model.undo(), Changed::None);
}

#[test]
fn no_op_delete_and_paste_also_break_typing() {
    let actions: [fn(&mut TextBox) -> Changed; 2] = [TextBox::delete, |m| m.paste("")];
    for action in actions {
        let mut model = TextBox::new();
        model.insert("a");
        assert_eq!(action(&mut model), Changed::None);
        model.insert("b");
        model.undo();
        assert_eq!(model.text(), "a");
    }
}

#[test]
fn new_edit_invalidates_redo_but_no_op_does_not() {
    let mut model = TextBox::new();
    model.insert("abc");
    model.undo();
    model.insert("\n");
    assert_eq!(model.redo(), Changed::Text);
    model.undo();
    model.insert("z");
    assert_eq!(model.redo(), Changed::None);
    assert_eq!(model.text(), "z");
    model.undo();
    assert_eq!(model.text(), "");
}

#[test]
fn history_retains_only_one_hundred_steps() {
    let mut model = TextBox::new();
    for _ in 0..105 {
        model.paste("x");
    }
    for _ in 0..100 {
        assert_eq!(model.undo(), Changed::Text);
    }
    assert_eq!(model.text(), "xxxxx");
    assert_eq!(model.undo(), Changed::None);
    for _ in 0..100 {
        assert_eq!(model.redo(), Changed::Text);
    }
    assert_eq!(model.text().chars().count(), 105);
    assert_eq!(model.redo(), Changed::None);
}

#[test]
fn composition_display_cursor_commit_and_undo() {
    let mut model = TextBox::from_text("a😀b");
    model.set_selection(2, 2);
    assert_eq!(model.set_composition("中文😀", 2), Changed::Text);
    assert_eq!(model.text(), "a😀b");
    assert_eq!(model.display_text(), ("a😀中文😀b".to_owned(), Some(2..5)));
    assert_eq!(model.composition_cursor(), Some(4));
    assert_eq!(model.set_composition("中文😀", 1), Changed::Caret);
    assert_eq!(model.set_composition("中文😀", 1), Changed::None);
    assert_eq!(model.commit_composition("你好"), Changed::Text);
    assert_eq!(model.display_text(), ("a😀你好b".to_owned(), None));
    assert_eq!(model.composition_cursor(), None);
    assert_eq!(model.caret(), 4);
    model.undo();
    assert_eq!((model.text(), model.caret()), ("a😀b", 2));
    assert_eq!(model.undo(), Changed::None);
    model.redo();
    assert_eq!(model.text(), "a😀你好b");
}

#[test]
fn composition_cancel_preserves_selection_history_and_redo() {
    let mut model = TextBox::new();
    model.insert("abc");
    model.undo();
    model.set_composition("候補", usize::MAX);
    assert_eq!(model.composition_cursor(), Some(2));
    assert_eq!(model.cancel_composition(), Changed::Text);
    assert_eq!(model.cancel_composition(), Changed::None);
    assert_eq!(model.undo(), Changed::None);
    assert_eq!(model.redo(), Changed::Text);
    model.set_selection(3, 1);
    model.set_composition("字", 0);
    assert_eq!(model.display_text(), ("a字bc".to_owned(), Some(1..2)));
    model.cancel_composition();
    assert_eq!((model.anchor(), model.caret()), (3, 1));
    model.set_composition("字", 0);
    model.commit_composition("文");
    assert_eq!(model.text(), "a文");
    model.undo();
    assert_eq!((model.text(), model.anchor(), model.caret()), ("abc", 3, 1));
    model.undo();
    assert_eq!(model.text(), "");
}

#[test]
fn composition_updates_and_empty_commit_do_not_add_history() {
    let mut model = TextBox::new();
    model.set_composition("中", 1);
    model.set_composition("中文", 2);
    model.commit_composition("");
    assert_eq!(model.undo(), Changed::None);
    model.insert("a");
    model.set_composition("", 0);
    assert_eq!(model.display_text(), ("a".to_owned(), Some(1..1)));
    assert_eq!(model.cancel_composition(), Changed::Text);
    model.insert("b");
    model.undo();
    assert_eq!(model.text(), "a");
}

#[test]
fn undo_redo_and_moves_cancel_composition() {
    for action in [TextBox::undo, TextBox::redo] {
        let mut model = TextBox::new();
        model.insert("a");
        model.set_composition("字", 1);
        assert_eq!(action(&mut model), Changed::Text);
        assert_eq!(model.text(), "a");
        assert_eq!(model.display_text().1, None);
        model.undo();
        assert_eq!(model.text(), "");
    }
    let mut model = TextBox::from_text("a");
    model.set_composition("字", 1);
    assert_eq!(model.home(false), Changed::Text);
    assert_eq!(model.display_text(), ("a".to_owned(), None));
}

#[test]
fn offset_conversions_clamp_and_round_surrogates_down() {
    for (offset, byte, utf16) in [(0, 0, 0), (1, 1, 1), (2, 5, 3), (3, 6, 4), (usize::MAX, 6, 4)] {
        assert_eq!(char_to_byte("a😀b", offset), byte);
        assert_eq!(char_to_utf16("a😀b", offset), utf16);
    }
    for (units, chars) in [(0, 0), (1, 1), (2, 1), (3, 2), (4, 3), (usize::MAX, 3)] {
        assert_eq!(utf16_to_char("a😀b", units), chars);
    }
    for text in ["", "Привіт", "😀😀", "e\u{301}"] {
        for offset in 0..=text.chars().count() {
            assert_eq!(utf16_to_char(text, char_to_utf16(text, offset)), offset);
            assert!(text.is_char_boundary(char_to_byte(text, offset)));
        }
    }
}

#[test]
fn max_len_truncates_at_scalar_boundaries_and_accounts_for_selection() {
    let mut model = TextBox::new();
    assert_eq!(model.set_max_len(Some(3)), Changed::None);
    model.insert("а😀e\u{301}f");
    assert_eq!((model.text(), model.caret()), ("а😀e", 3));
    assert_eq!(model.insert("x"), Changed::None);
    model.set_selection(1, 2);
    model.paste("🦀б");
    assert_eq!(model.text(), "а🦀e");
    model.set_max_len(Some(1));
    assert_eq!(model.insert("z"), Changed::None);
    assert_eq!(model.text(), "а🦀e");
    model.select_all();
    model.insert("😀z");
    assert_eq!(model.text(), "😀");
    model.set_max_len(None);
    model.insert("z");
    assert_eq!(model.text(), "😀z");
    model.set_max_len(Some(0));
    model.select_all();
    model.insert("a");
    assert_eq!(model.text(), "");
}

#[test]
fn composition_can_exceed_limit_but_commit_obeys_it() {
    let mut model = TextBox::from_text("a");
    model.set_max_len(Some(2));
    model.set_composition("😀中文", 3);
    assert_eq!(model.display_text().0, "a😀中文");
    model.commit_composition("😀中文");
    assert_eq!(model.text(), "a😀");
    model.undo();
    assert_eq!(model.text(), "a");
}

#[test]
fn single_line_sanitization_is_shared_by_all_input_paths() {
    let input = "\0a\r\n\t😀\u{7f}\u{85}б\u{2028}\u{2029}";
    assert_eq!(TextBox::from_text(input).text(), "a😀б");
    let mut model = TextBox::new();
    model.insert(input);
    assert_eq!(model.text(), "a😀б");
    model.select_all();
    model.paste(input);
    assert_eq!(model.text(), "a😀б");
    model.set_composition(input, usize::MAX);
    assert_eq!(model.display_text().0, "a😀бa😀б");
    assert_eq!(model.composition_cursor(), Some(6));
    model.select_all();
    model.commit_composition(input);
    assert_eq!(model.text(), "a😀б");
}

#[test]
fn arbitrary_positions_are_clamped_and_empty_operations_are_safe() {
    let mut model = TextBox::new();
    for action in [
        TextBox::backspace,
        TextBox::delete,
        TextBox::delete_word_left,
        TextBox::delete_word_right,
        TextBox::undo,
        TextBox::redo,
    ] {
        assert_eq!(action(&mut model), Changed::None);
    }
    assert_eq!(model.set_selection(usize::MAX, usize::MAX), Changed::None);
    assert_eq!(model.select_all(), Changed::None);
    model.insert("😀б");
    model.set_selection(usize::MAX, 0);
    assert_eq!((model.anchor(), model.caret()), (2, 0));
    model.set_selection(usize::MAX, usize::MAX);
    assert_eq!((model.anchor(), model.caret()), (2, 2));
}
