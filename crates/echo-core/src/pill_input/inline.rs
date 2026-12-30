//! Typing inside the bar's pill: which events take or leave the focus, the editing keys,
//! and the snapshot of the field that the bar draws.

use std::ops::Range;

use crate::textbox::TextBox;

/// Narrowest pill (DIPs) that can hold a field; a vertical bar's tile is narrower.
pub const MIN_W: f32 = 120.0;

/// Whether the field is typed into on the bar itself, not in a window beside it.
pub fn fits(vertical_dock: bool, pill_w: f32) -> bool {
    !vertical_dock && pill_w >= MIN_W
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusEvent {
    /// A click on the pill.
    Click,
    /// Alt+Space.
    Hotkey,
    /// Esc with no list to close.
    Escape,
    /// The keyboard went to another window.
    Blur,
    /// A click on another part of the bar.
    ClickElsewhere,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    None,
    Take,
    Release,
}

/// What `event` does to the focus of a pill that is `focused` or not.
pub fn focus(focused: bool, event: FocusEvent) -> Change {
    match (event, focused) {
        (FocusEvent::Click | FocusEvent::Hotkey, false) => Change::Take,
        (FocusEvent::Click, true) => Change::None,
        (_, true) => Change::Release,
        (_, false) => Change::None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKey {
    Left,
    Right,
    Home,
    End,
    Backspace,
    Delete,
    /// A letter pressed with Ctrl.
    Ctrl(char),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Edit {
    /// The text changed: suggestions must be recomputed.
    pub changed: bool,
    /// Text for the clipboard.
    pub copy: Option<String>,
}

/// One editing key. `paste` is the clipboard's text, read by the host for Ctrl+V.
pub fn edit(tb: &mut TextBox, key: EditKey, shift: bool, ctrl: bool, paste: Option<&str>) -> Edit {
    let mut out = Edit::default();
    // The IME owns the keys while composing.
    if tb.composition_cursor().is_some() {
        return out;
    }
    let before = tb.text().to_owned();
    match key {
        EditKey::Left if ctrl => drop(tb.word_left(shift)),
        EditKey::Right if ctrl => drop(tb.word_right(shift)),
        EditKey::Left => drop(tb.left(shift)),
        EditKey::Right => drop(tb.right(shift)),
        EditKey::Home => drop(tb.home(shift)),
        EditKey::End => drop(tb.end(shift)),
        EditKey::Backspace if ctrl => drop(tb.delete_word_left()),
        EditKey::Delete if ctrl => drop(tb.delete_word_right()),
        EditKey::Backspace => drop(tb.backspace()),
        EditKey::Delete => drop(tb.delete()),
        EditKey::Ctrl(c) => match c.to_ascii_lowercase() {
            'a' => drop(tb.select_all()),
            'c' if !tb.selection().is_empty() => out.copy = Some(tb.copy()),
            'x' if !tb.selection().is_empty() => out.copy = Some(tb.cut().0),
            'v' => {
                if let Some(text) = paste {
                    tb.paste(text);
                }
            }
            'z' if shift => drop(tb.redo()),
            'z' => drop(tb.undo()),
            'y' => drop(tb.redo()),
            _ => {}
        },
    }
    out.changed = tb.text() != before;
    out
}

/// What the bar draws in the pill. Offsets are in characters of `text`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FieldView {
    pub focused: bool,
    /// A request is streaming: the placeholder says so.
    pub busy: bool,
    /// Committed text with the IME's uncommitted text in place.
    pub text: String,
    pub caret: usize,
    pub selection: Range<usize>,
    /// Range of the uncommitted text, to underline.
    pub preedit: Option<Range<usize>>,
}

impl FieldView {
    pub fn of(tb: &TextBox, focused: bool, busy: bool) -> Self {
        let (text, preedit) = tb.display_text();
        let caret = tb.composition_cursor().unwrap_or_else(|| tb.caret());
        let selection = if preedit.is_none() { tb.selection() } else { caret..caret };
        Self { focused, busy, text, caret, selection, preedit }
    }
}

/// The character boundary nearest to `x`, for a text of `len` characters where `edge(i)` is
/// the width of the first `i`. Binary search: a long draft is not measured character by character.
pub fn caret_at(len: usize, x: f32, mut edge: impl FnMut(usize) -> f32) -> usize {
    let (mut low, mut high) = (0, len);
    while low < high {
        let mid = (low + high) / 2;
        if (edge(mid) + edge(mid + 1)) / 2.0 < x {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    low
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_takes_focus_and_keeps_it_while_the_hotkey_toggles() {
        use Change::*;
        use FocusEvent::*;
        assert_eq!(focus(false, Click), Take);
        assert_eq!(focus(true, Click), None);
        assert_eq!(focus(false, Hotkey), Take);
        assert_eq!(focus(true, Hotkey), Release);
        for event in [Escape, Blur, ClickElsewhere] {
            assert_eq!(focus(true, event), Release);
            assert_eq!(focus(false, event), None);
        }
    }

    #[test]
    fn only_a_wide_pill_on_a_horizontal_bar_is_typed_into() {
        assert!(fits(false, 236.0));
        assert!(!fits(true, 236.0));
        assert!(!fits(false, 44.0));
    }

    #[test]
    fn editing_keys() {
        let mut tb = TextBox::from_text("hello world");
        assert!(edit(&mut tb, EditKey::Backspace, false, false, None).changed);
        assert!(!edit(&mut tb, EditKey::Home, false, false, None).changed);
        assert!(edit(&mut tb, EditKey::Delete, false, false, None).changed);
        assert_eq!(tb.text(), "ello worl");
        edit(&mut tb, EditKey::Right, true, false, None);
        assert_eq!(tb.selection(), 0..1);
        edit(&mut tb, EditKey::End, false, false, None);
        edit(&mut tb, EditKey::Left, false, false, None);
        assert_eq!(tb.caret(), 8);
        edit(&mut tb, EditKey::Ctrl('A'), false, true, None);
        assert_eq!(edit(&mut tb, EditKey::Ctrl('C'), false, true, None).copy.as_deref(), Some("ello worl"));
        let cut = edit(&mut tb, EditKey::Ctrl('X'), false, true, None);
        assert_eq!((cut.copy.as_deref(), cut.changed, tb.text()), (Some("ello worl"), true, ""));
        assert!(edit(&mut tb, EditKey::Ctrl('V'), false, true, Some("Київ\n")).changed);
        assert_eq!(tb.text(), "Київ");
    }

    #[test]
    fn composition_blocks_keys_and_shows_in_the_view() {
        let mut tb = TextBox::from_text("ab");
        tb.set_composition("かな", 1);
        assert_eq!(edit(&mut tb, EditKey::Backspace, false, false, None), Edit::default());
        let view = FieldView::of(&tb, true, false);
        assert_eq!((view.text.as_str(), view.caret, view.preedit), ("abかな", 3, Some(2..4)));
        assert!(view.selection.is_empty());
    }

    #[test]
    fn a_click_picks_the_nearest_boundary() {
        let edges = [0.0, 8.0, 14.0, 24.0];
        let at = |x| caret_at(3, x, |i| edges[i]);
        assert_eq!((at(-5.0), at(3.0), at(5.0), at(12.0), at(100.0)), (0, 0, 1, 2, 3));
        assert_eq!(caret_at(0, 3.0, |_| 0.0), 0);
    }
}
