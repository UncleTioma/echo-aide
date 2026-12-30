//! Single-line editing in Unicode scalar offsets; no platform or drawing state.

use std::ops::Range;

/// Lets the UI distinguish layout changes from selection-only repaints.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Changed {
    None,
    Caret,
    /// Includes uncommitted display text and its underline range.
    Text,
}

/// Clamps past the end so platform hit testing cannot create invalid slices.
pub fn char_to_byte(text: &str, offset: usize) -> usize {
    text.char_indices().nth(offset).map_or(text.len(), |(i, _)| i)
}

/// Bridges scalar positions to DirectWrite and IME code-unit positions.
pub fn char_to_utf16(text: &str, offset: usize) -> usize {
    text.chars().take(offset).map(char::len_utf16).sum()
}

/// Rounds an offset inside a surrogate pair down; clamps past the end.
pub fn utf16_to_char(text: &str, offset: usize) -> usize {
    let mut units = 0;
    for (index, ch) in text.chars().enumerate() {
        units += ch.len_utf16();
        if units > offset {
            return index;
        }
    }
    text.chars().count()
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct State {
    text: String,
    caret: usize,
    anchor: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Composition {
    text: String,
    cursor: usize,
}

/// Owns valid scalar positions, keeping byte slicing out of UI code.
#[derive(Clone, Debug, Default)]
pub struct TextBox {
    state: State,
    max_len: Option<usize>,
    undo: Vec<State>,
    redo: Vec<State>,
    typing: bool,
    composition: Option<Composition>,
}

impl TextBox {
    /// Starts without history, ready for typed input.
    pub fn new() -> Self {
        Self::default()
    }

    /// Sanitizes initial content without making it an undoable edit.
    pub fn from_text(text: &str) -> Self {
        let text = clean(text).collect::<String>();
        let caret = text.chars().count();
        Self { state: State { text, caret, anchor: caret }, ..Self::default() }
    }

    /// Exposes committed content independently of the IME overlay.
    pub fn text(&self) -> &str {
        &self.state.text
    }

    /// Scalar positions are suitable for subsequent model operations.
    pub fn caret(&self) -> usize {
        self.state.caret
    }

    /// Keeps the stationary selection endpoint available to hit testing.
    pub fn anchor(&self) -> usize {
        self.state.anchor
    }

    /// Returns ordered scalar endpoints for painting and replacement.
    pub fn selection(&self) -> Range<usize> {
        self.caret().min(self.anchor())..self.caret().max(self.anchor())
    }

    /// Limits future insertion; existing content and history stay intact.
    pub fn set_max_len(&mut self, max_len: Option<usize>) -> Changed {
        self.typing = false;
        self.max_len = max_len;
        Changed::None
    }

    /// Clamps mouse or accessibility positions and ends a typing group.
    pub fn set_selection(&mut self, anchor: usize, caret: usize) -> Changed {
        let before = self.view();
        self.typing = false;
        self.composition = None;
        let len = self.text().chars().count();
        self.state.anchor = anchor.min(len);
        self.state.caret = caret.min(len);
        self.changed(before)
    }

    /// Collapses a selection to its left edge unless extending it.
    pub fn left(&mut self, extend_selection: bool) -> Changed {
        let target = if !extend_selection && !self.selection().is_empty() {
            self.selection().start
        } else {
            self.caret().saturating_sub(1)
        };
        self.move_to(target, extend_selection)
    }

    /// Collapses a selection to its right edge unless extending it.
    pub fn right(&mut self, extend_selection: bool) -> Changed {
        let target = if !extend_selection && !self.selection().is_empty() {
            self.selection().end
        } else {
            self.caret().saturating_add(1)
        };
        self.move_to(target, extend_selection)
    }

    /// Skips separators, then the preceding alphanumeric run.
    pub fn word_left(&mut self, extend_selection: bool) -> Changed {
        self.move_to(self.word_start(), extend_selection)
    }

    /// Skips the current alphanumeric run, then separators to the next run.
    pub fn word_right(&mut self, extend_selection: bool) -> Changed {
        self.move_to(self.next_word(), extend_selection)
    }

    /// Keeps Shift+Home consistent with other selection moves.
    pub fn home(&mut self, extend_selection: bool) -> Changed {
        self.move_to(0, extend_selection)
    }

    /// Uses scalar length rather than byte length for Shift+End.
    pub fn end(&mut self, extend_selection: bool) -> Changed {
        self.move_to(self.text().chars().count(), extend_selection)
    }

    /// Preserves a forward selection for keyboard replacement.
    pub fn select_all(&mut self) -> Changed {
        self.set_selection(0, self.text().chars().count())
    }

    /// Consecutive calls coalesce as typing; use `paste` for clipboard input.
    pub fn insert(&mut self, text: &str) -> Changed {
        self.replace(text, true)
    }

    /// Clipboard insertion is isolated from adjacent typing in history.
    pub fn paste(&mut self, text: &str) -> Changed {
        self.replace(text, false)
    }

    /// Returns owned clipboard data without platform dependencies.
    pub fn copy(&self) -> String {
        let range = self.selection();
        self.text()[char_to_byte(self.text(), range.start)..char_to_byte(self.text(), range.end)].to_owned()
    }

    /// Returns clipboard data alongside the repaint required by removal.
    pub fn cut(&mut self) -> (String, Changed) {
        let text = self.copy();
        let changed = self.replace("", false);
        (text, changed)
    }

    /// Selection removal takes precedence over a single scalar deletion.
    pub fn backspace(&mut self) -> Changed {
        self.remove(self.caret().saturating_sub(1)..self.caret())
    }

    /// Selection removal takes precedence over a single scalar deletion.
    pub fn delete(&mut self) -> Changed {
        self.remove(self.caret()..self.caret().saturating_add(1))
    }

    /// Shares word boundaries with Ctrl+Left.
    pub fn delete_word_left(&mut self) -> Changed {
        self.remove(self.word_start()..self.caret())
    }

    /// Shares word boundaries with Ctrl+Right.
    pub fn delete_word_right(&mut self) -> Changed {
        self.remove(self.caret()..self.next_word())
    }

    /// Cancels an active IME overlay first, leaving committed history untouched.
    pub fn undo(&mut self) -> Changed {
        self.typing = false;
        if self.composition.is_some() {
            return self.cancel_composition();
        }
        let before = self.view();
        if let Some(state) = self.undo.pop() {
            self.redo.push(std::mem::replace(&mut self.state, state));
        }
        self.changed(before)
    }

    /// Cancels an active IME overlay first, just as undo does.
    pub fn redo(&mut self) -> Changed {
        self.typing = false;
        if self.composition.is_some() {
            return self.cancel_composition();
        }
        let before = self.view();
        if let Some(state) = self.redo.pop() {
            self.undo.push(std::mem::replace(&mut self.state, state));
        }
        self.changed(before)
    }

    /// Cursor is a scalar offset within sanitized preedit text, clamped to its end.
    /// The overlay is inserted at the committed caret; selection stays unchanged.
    pub fn set_composition(&mut self, text: &str, cursor: usize) -> Changed {
        let before = self.view();
        self.typing = false;
        let text: String = clean(text).collect();
        let cursor = cursor.min(text.chars().count());
        self.composition = Some(Composition { text, cursor });
        self.changed(before)
    }

    /// Commits as one isolated edit, replacing the original selection if present.
    pub fn commit_composition(&mut self, text: &str) -> Changed {
        self.replace(text, false)
    }

    /// Discards preedit without adding history or clearing redo.
    pub fn cancel_composition(&mut self) -> Changed {
        let before = self.view();
        self.typing = false;
        self.composition = None;
        self.changed(before)
    }

    /// The optional underline range uses scalar offsets in the returned display.
    pub fn display_text(&self) -> (String, Option<Range<usize>>) {
        let mut text = self.state.text.clone();
        let range = self.composition.as_ref().map(|composition| {
            text.insert_str(char_to_byte(&text, self.caret()), &composition.text);
            self.caret()..self.caret() + composition.text.chars().count()
        });
        (text, range)
    }

    /// Gives the display caret during preedit without changing committed positions.
    pub fn composition_cursor(&self) -> Option<usize> {
        self.composition.as_ref().map(|composition| self.caret() + composition.cursor)
    }

    fn move_to(&mut self, target: usize, extend: bool) -> Changed {
        let anchor = if extend { self.anchor() } else { target };
        self.set_selection(anchor, target)
    }

    fn word_start(&self) -> usize {
        let chars: Vec<char> = self.text().chars().collect();
        let mut pos = self.caret();
        while pos > 0 && !chars[pos - 1].is_alphanumeric() {
            pos -= 1;
        }
        while pos > 0 && chars[pos - 1].is_alphanumeric() {
            pos -= 1;
        }
        pos
    }

    fn next_word(&self) -> usize {
        let chars: Vec<char> = self.text().chars().collect();
        let mut pos = self.caret();
        while pos < chars.len() && chars[pos].is_alphanumeric() {
            pos += 1;
        }
        while pos < chars.len() && !chars[pos].is_alphanumeric() {
            pos += 1;
        }
        pos
    }

    fn remove(&mut self, fallback: Range<usize>) -> Changed {
        let before = self.view();
        let original = self.state.clone();
        self.typing = false;
        self.composition = None;
        if self.selection().is_empty() {
            self.state.anchor = fallback.start.min(self.text().chars().count());
            self.state.caret = fallback.end.min(self.text().chars().count());
        }
        self.replace_raw("");
        self.record(original, false);
        self.changed(before)
    }

    fn replace(&mut self, text: &str, typed: bool) -> Changed {
        let before = self.view();
        let original = self.state.clone();
        let coalesce = typed && self.typing && self.selection().is_empty();
        self.composition = None;
        let range = self.selection();
        let remaining = self.text().chars().count() - range.len();
        let capacity = self.max_len.map_or(usize::MAX, |limit| limit.saturating_sub(remaining));
        let text: String = clean(text).take(capacity).collect();
        self.replace_raw(&text);
        let edited = self.record(original, coalesce);
        self.typing = typed && (edited || self.typing);
        self.changed(before)
    }

    fn replace_raw(&mut self, text: &str) {
        let range = self.selection();
        let bytes = char_to_byte(self.text(), range.start)..char_to_byte(self.text(), range.end);
        self.state.text.replace_range(bytes, text);
        self.state.caret = range.start + text.chars().count();
        self.state.anchor = self.caret();
    }

    fn record(&mut self, original: State, coalesce: bool) -> bool {
        if original.text == self.state.text {
            return false;
        }
        if !coalesce {
            if self.undo.len() == 100 {
                self.undo.remove(0);
            }
            self.undo.push(original);
        }
        self.redo.clear();
        true
    }

    fn view(&self) -> (State, Option<Composition>) {
        (self.state.clone(), self.composition.clone())
    }

    fn changed(&self, before: (State, Option<Composition>)) -> Changed {
        let (state, composition) = before;
        if state.text != self.state.text
            || composition.as_ref().map(|c| &c.text) != self.composition.as_ref().map(|c| &c.text)
        {
            Changed::Text
        } else if state != self.state || composition != self.composition {
            Changed::Caret
        } else {
            Changed::None
        }
    }
}

fn clean(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars().filter(|ch| !ch.is_control() && *ch != '\u{2028}' && *ch != '\u{2029}')
}
