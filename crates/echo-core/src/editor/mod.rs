//! Multi-line editor model in Unicode scalar offsets with line-gap storage, undo grouping, IME preedit, and soft wrap.

mod buffer;
mod history;
mod wrap;

#[cfg(test)]
mod tests;

pub use crate::textbox::Changed;
pub(crate) use buffer::word_range_col;
pub use buffer::Pos;
pub use wrap::{TextMeasure, VisualPos, VisualRowInfo, WrapLayout, WrapSlice};

use crate::textbox::char_to_byte;
use buffer::{
    advance_pos, next_grapheme_col, next_word_col, normalize_inline, normalize_lines, prev_grapheme_col,
    snap_to_grapheme, word_start_col, GapLines,
};
use history::{EditDelta, GroupKind, History};
use std::borrow::Cow;
use std::hash::{Hash, Hasher};
use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Composition {
    text: String,
    char_len: usize,
    cursor: usize,
    hash: u64,
}

#[derive(Clone, Debug, Default)]
pub struct Editor {
    lines: GapLines,
    anchor: Pos,
    head: Pos,
    /// Keeps caret at the end of the preceding visual row at a soft-wrap boundary.
    upstream: bool,
    preferred_x: Option<f32>,
    max_len: Option<usize>,
    history: History,
    composition: Option<Composition>,
}

impl Editor {
    pub fn new() -> Self {
        Self::default()
    }

    /// Normalizes initial content without creating an undo entry.
    pub fn from_text(text: &str) -> Self {
        let lines = GapLines::from_text(text);
        let last_line = lines.line_count().saturating_sub(1);
        let end = Pos::new(last_line, lines.line_len(last_line));
        Self { lines, anchor: end, head: end, ..Self::default() }
    }

    pub fn is_empty(&self) -> bool {
        self.lines.total_chars() == 0
    }

    pub fn line_count(&self) -> usize {
        self.lines.line_count()
    }

    pub fn total_chars(&self) -> usize {
        self.lines.total_chars()
    }

    pub fn line_text(&self, line: usize) -> &str {
        self.lines.line_str(line)
    }

    pub fn line_len(&self, line: usize) -> usize {
        self.lines.line_len(line)
    }

    pub fn line_meta(&self, line: usize) -> (u64, u64) {
        self.lines.line_meta(line)
    }

    pub fn text(&self) -> String {
        self.lines.text()
    }

    pub fn head(&self) -> Pos {
        self.head
    }

    pub fn caret(&self) -> Pos {
        self.head
    }

    pub fn anchor(&self) -> Pos {
        self.anchor
    }

    pub fn selection(&self) -> Range<Pos> {
        if self.anchor <= self.head {
            self.anchor..self.head
        } else {
            self.head..self.anchor
        }
    }

    pub fn has_selection(&self) -> bool {
        self.anchor != self.head
    }

    pub fn affinity_upstream(&self) -> bool {
        self.upstream
    }

    pub fn preferred_x(&self) -> Option<f32> {
        self.preferred_x
    }

    pub fn is_composing(&self) -> bool {
        self.composition.is_some()
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    pub fn pos_to_offset(&self, pos: Pos) -> usize {
        self.lines.pos_to_offset(pos)
    }

    pub fn offset_to_pos(&self, offset: usize) -> Pos {
        self.lines.offset_to_pos(offset)
    }

    pub fn word_range_at(&self, pos: Pos) -> Range<Pos> {
        let pos = self.lines.clamp_pos(pos);
        let range = word_range_col(self.line_text(pos.line), pos.col);
        Pos::new(pos.line, range.start)..Pos::new(pos.line, range.end)
    }

    pub fn line_range(&self, line: usize) -> Range<Pos> {
        let line = line.min(self.line_count().saturating_sub(1));
        if line + 1 < self.line_count() {
            Pos::new(line, 0)..Pos::new(line + 1, 0)
        } else {
            Pos::new(line, 0)..Pos::new(line, self.line_len(line))
        }
    }

    pub fn set_max_len(&mut self, max_len: Option<usize>) -> Changed {
        self.history.break_group();
        self.max_len = max_len;
        Changed::None
    }

    pub fn set_selection(&mut self, anchor: Pos, head: Pos) -> Changed {
        self.set_selection_with_affinity(anchor, head, false)
    }

    pub fn set_selection_with_affinity(&mut self, anchor: Pos, head: Pos, upstream: bool) -> Changed {
        let prev = (self.anchor, self.head, self.upstream, self.composition.is_some());
        self.history.break_group();
        self.preferred_x = None;
        let had_comp = self.composition.take().is_some();
        self.anchor = self.snap_pos(anchor);
        self.head = self.snap_pos(head);
        self.upstream = upstream;
        if had_comp {
            Changed::Text
        } else if (self.anchor, self.head, self.upstream, false) != prev {
            Changed::Caret
        } else {
            Changed::None
        }
    }

    pub fn select_all(&mut self) -> Changed {
        let last = self.line_count().saturating_sub(1);
        self.set_selection(Pos::new(0, 0), Pos::new(last, self.line_len(last)))
    }

    pub fn left(&mut self, extend: bool) -> Changed {
        let target = if !extend && self.has_selection() {
            self.selection().start
        } else if self.head.col > 0 {
            let col = prev_grapheme_col(self.line_text(self.head.line), self.head.col);
            Pos::new(self.head.line, col)
        } else if self.head.line > 0 {
            let line = self.head.line - 1;
            Pos::new(line, self.line_len(line))
        } else {
            Pos::new(0, 0)
        };
        self.move_to(target, extend, false)
    }

    pub fn right(&mut self, extend: bool) -> Changed {
        let target = if !extend && self.has_selection() {
            self.selection().end
        } else {
            let len = self.line_len(self.head.line);
            if self.head.col < len {
                let col = next_grapheme_col(self.line_text(self.head.line), self.head.col);
                Pos::new(self.head.line, col)
            } else if self.head.line + 1 < self.line_count() {
                Pos::new(self.head.line + 1, 0)
            } else {
                self.head
            }
        };
        self.move_to(target, extend, false)
    }

    pub fn word_left(&mut self, extend: bool) -> Changed {
        let target =
            if !extend && self.has_selection() { self.selection().start } else { self.word_left_pos(self.head) };
        self.move_to(target, extend, false)
    }

    pub fn word_right(&mut self, extend: bool) -> Changed {
        let target =
            if !extend && self.has_selection() { self.selection().end } else { self.word_right_pos(self.head) };
        self.move_to(target, extend, false)
    }

    pub fn home_logical(&mut self, extend: bool) -> Changed {
        self.move_to(Pos::new(self.head.line, 0), extend, false)
    }

    pub fn end_logical(&mut self, extend: bool) -> Changed {
        self.move_to(Pos::new(self.head.line, self.line_len(self.head.line)), extend, false)
    }

    pub fn doc_start(&mut self, extend: bool) -> Changed {
        self.move_to(Pos::new(0, 0), extend, false)
    }

    pub fn doc_end(&mut self, extend: bool) -> Changed {
        let last = self.line_count().saturating_sub(1);
        self.move_to(Pos::new(last, self.line_len(last)), extend, false)
    }

    pub fn home_visual(&mut self, layout: &WrapLayout, extend: bool) -> Changed {
        let row = layout.visual_row_for_pos(self.head, self.upstream);
        let Some(info) = layout.row_info(row) else {
            return self.home_logical(extend);
        };
        self.move_to(Pos::new(info.line, info.start_col), extend, false)
    }

    pub fn end_visual(&mut self, layout: &WrapLayout, extend: bool) -> Changed {
        let row = layout.visual_row_for_pos(self.head, self.upstream);
        let Some(info) = layout.row_info(row) else {
            return self.end_logical(extend);
        };
        self.move_to(Pos::new(info.line, info.end_col), extend, !info.is_last_in_line)
    }

    pub fn move_up(&mut self, layout: &WrapLayout, extend: bool, measurer: &mut dyn TextMeasure) -> Changed {
        self.move_vertical(layout, -1, extend, measurer)
    }

    pub fn move_down(&mut self, layout: &WrapLayout, extend: bool, measurer: &mut dyn TextMeasure) -> Changed {
        self.move_vertical(layout, 1, extend, measurer)
    }

    pub fn page_up(
        &mut self,
        layout: &WrapLayout,
        visible_rows: usize,
        extend: bool,
        measurer: &mut dyn TextMeasure,
    ) -> Changed {
        let step = visible_rows.max(1) as isize;
        self.move_vertical(layout, -step, extend, measurer)
    }

    pub fn page_down(
        &mut self,
        layout: &WrapLayout,
        visible_rows: usize,
        extend: bool,
        measurer: &mut dyn TextMeasure,
    ) -> Changed {
        let step = visible_rows.max(1) as isize;
        self.move_vertical(layout, step, extend, measurer)
    }

    pub fn insert(&mut self, text: &str) -> Changed {
        self.replace_selection(text, GroupKind::Insert)
    }

    pub fn paste(&mut self, text: &str) -> Changed {
        self.replace_selection(text, GroupKind::None)
    }

    pub fn copy(&self) -> String {
        self.lines.slice_range(self.selection())
    }

    pub fn cut(&mut self) -> (String, Changed) {
        let text = self.copy();
        let changed = self.replace_selection("", GroupKind::None);
        (text, changed)
    }

    pub fn backspace(&mut self) -> Changed {
        if self.has_selection() {
            return self.replace_selection("", GroupKind::None);
        }
        let start = if self.head.col > 0 {
            Pos::new(self.head.line, prev_grapheme_col(self.line_text(self.head.line), self.head.col))
        } else if self.head.line > 0 {
            let line = self.head.line - 1;
            Pos::new(line, self.line_len(line))
        } else {
            return self.clear_composition_only();
        };
        self.delete_range(start..self.head, GroupKind::Backspace)
    }

    pub fn delete(&mut self) -> Changed {
        if self.has_selection() {
            return self.replace_selection("", GroupKind::None);
        }
        let len = self.line_len(self.head.line);
        let end = if self.head.col < len {
            Pos::new(self.head.line, next_grapheme_col(self.line_text(self.head.line), self.head.col))
        } else if self.head.line + 1 < self.line_count() {
            Pos::new(self.head.line + 1, 0)
        } else {
            return self.clear_composition_only();
        };
        self.delete_range(self.head..end, GroupKind::Delete)
    }

    pub fn delete_word_left(&mut self) -> Changed {
        if self.has_selection() {
            return self.replace_selection("", GroupKind::None);
        }
        let start = self.word_left_pos(self.head);
        if start == self.head {
            return self.clear_composition_only();
        }
        self.delete_range(start..self.head, GroupKind::None)
    }

    pub fn delete_word_right(&mut self) -> Changed {
        if self.has_selection() {
            return self.replace_selection("", GroupKind::None);
        }
        let end = self.word_right_pos(self.head);
        if end == self.head {
            return self.clear_composition_only();
        }
        self.delete_range(self.head..end, GroupKind::None)
    }

    pub fn undo(&mut self) -> Changed {
        self.history.break_group();
        self.preferred_x = None;
        if self.composition.is_some() {
            return self.cancel_composition();
        }
        let Some(delta) = self.history.pop_undo() else {
            return Changed::None;
        };
        let end = advance_pos(delta.start, &delta.new_text);
        let norm = normalize_lines(&delta.old_text, None);
        self.lines.replace_range(delta.start..end, norm);
        self.anchor = self.lines.clamp_pos(delta.anchor_before);
        self.head = self.lines.clamp_pos(delta.head_before);
        self.upstream = false;
        Changed::Text
    }

    pub fn redo(&mut self) -> Changed {
        self.history.break_group();
        self.preferred_x = None;
        if self.composition.is_some() {
            return self.cancel_composition();
        }
        let Some(delta) = self.history.pop_redo() else {
            return Changed::None;
        };
        let end = advance_pos(delta.start, &delta.old_text);
        let norm = normalize_lines(&delta.new_text, None);
        self.lines.replace_range(delta.start..end, norm);
        self.anchor = self.lines.clamp_pos(delta.anchor_after);
        self.head = self.lines.clamp_pos(delta.head_after);
        self.upstream = false;
        Changed::Text
    }

    pub fn set_composition(&mut self, text: &str, cursor: usize) -> Changed {
        self.history.break_group();
        self.preferred_x = None;
        let text = normalize_inline(text);
        let char_len = text.chars().count();
        let cursor = cursor.min(char_len);
        let mut h = std::collections::hash_map::DefaultHasher::new();
        text.hash(&mut h);
        let next = Composition { text, char_len, cursor, hash: h.finish() };
        let changed = match &self.composition {
            Some(prev) if prev.text == next.text && prev.cursor == next.cursor => Changed::None,
            Some(prev) if prev.text == next.text => Changed::Caret,
            _ => Changed::Text,
        };
        self.composition = Some(next);
        changed
    }

    pub fn commit_composition(&mut self, text: &str) -> Changed {
        self.replace_selection(text, GroupKind::None)
    }

    pub fn cancel_composition(&mut self) -> Changed {
        self.history.break_group();
        if self.composition.take().is_some() {
            Changed::Text
        } else {
            Changed::None
        }
    }

    pub fn display_line(&self, line: usize) -> Cow<'_, str> {
        let raw = self.line_text(line);
        match &self.composition {
            Some(comp) if line == self.head.line && !comp.text.is_empty() => {
                let mut out = String::with_capacity(raw.len() + comp.text.len());
                let b = char_to_byte(raw, self.head.col);
                out.push_str(&raw[..b]);
                out.push_str(&comp.text);
                out.push_str(&raw[b..]);
                Cow::Owned(out)
            }
            _ => Cow::Borrowed(raw),
        }
    }

    pub fn composition_range(&self) -> Option<Range<Pos>> {
        self.composition.as_ref().map(|c| {
            let start = self.head;
            start..Pos::new(start.line, start.col + c.char_len)
        })
    }

    pub fn composition_cursor(&self) -> Option<Pos> {
        self.composition.as_ref().map(|c| Pos::new(self.head.line, self.head.col + c.cursor))
    }

    pub fn display_caret(&self) -> Pos {
        self.composition_cursor().unwrap_or(self.head)
    }

    pub(crate) fn composition_key(&self) -> Option<(usize, usize, u64)> {
        self.composition.as_ref().map(|c| (self.head.line, self.head.col, c.hash))
    }

    fn snap_pos(&self, pos: Pos) -> Pos {
        let pos = self.lines.clamp_pos(pos);
        Pos::new(pos.line, snap_to_grapheme(self.line_text(pos.line), pos.col))
    }

    fn move_to(&mut self, target: Pos, extend: bool, upstream: bool) -> Changed {
        let anchor = if extend { self.anchor } else { target };
        self.set_selection_with_affinity(anchor, target, upstream)
    }

    fn move_vertical(
        &mut self,
        layout: &WrapLayout,
        delta_rows: isize,
        extend: bool,
        measurer: &mut dyn TextMeasure,
    ) -> Changed {
        let had_comp = self.composition.take().is_some();
        self.history.break_group();
        if layout.total_rows() == 0 {
            return if had_comp { Changed::Text } else { Changed::None };
        }

        let (base_pos, base_up, reset_pref) = if !extend && self.has_selection() {
            let sel = self.selection();
            if delta_rows < 0 {
                (sel.start, false, true)
            } else {
                (sel.end, false, true)
            }
        } else {
            (self.head, self.upstream, false)
        };

        let vp = layout.pos_to_visual(base_pos, base_up, &self.display_line(base_pos.line), measurer);
        let pref_x = if reset_pref { vp.x } else { self.preferred_x.unwrap_or(vp.x) };
        let max_row = layout.total_rows().saturating_sub(1);
        let target_row = if delta_rows < 0 {
            let step = (-delta_rows) as usize;
            if vp.row == 0 && !reset_pref {
                self.preferred_x = Some(pref_x);
                return if had_comp { Changed::Text } else { Changed::None };
            }
            vp.row.saturating_sub(step)
        } else {
            let step = delta_rows as usize;
            if vp.row >= max_row && !reset_pref {
                self.preferred_x = Some(pref_x);
                return if had_comp { Changed::Text } else { Changed::None };
            }
            (vp.row + step).min(max_row)
        };

        let (new_pos, new_up) = layout.visual_to_pos(target_row, pref_x, |l| self.display_line(l), measurer);
        let prev = (self.anchor, self.head, self.upstream);
        self.head = new_pos;
        self.upstream = new_up;
        if !extend {
            self.anchor = new_pos;
        }
        self.preferred_x = Some(pref_x);
        if had_comp {
            Changed::Text
        } else if (self.anchor, self.head, self.upstream) != prev {
            Changed::Caret
        } else {
            Changed::None
        }
    }

    fn word_left_pos(&self, pos: Pos) -> Pos {
        if pos.col > 0 {
            Pos::new(pos.line, word_start_col(self.line_text(pos.line), pos.col))
        } else if pos.line > 0 {
            let prev = pos.line - 1;
            Pos::new(prev, self.line_len(prev))
        } else {
            Pos::new(0, 0)
        }
    }

    fn word_right_pos(&self, pos: Pos) -> Pos {
        let len = self.line_len(pos.line);
        if pos.col < len {
            Pos::new(pos.line, next_word_col(self.line_text(pos.line), pos.col))
        } else if pos.line + 1 < self.line_count() {
            Pos::new(pos.line + 1, 0)
        } else {
            pos
        }
    }

    fn clear_composition_only(&mut self) -> Changed {
        self.history.break_group();
        if self.composition.take().is_some() {
            Changed::Text
        } else {
            Changed::None
        }
    }

    fn replace_selection(&mut self, text: &str, group: GroupKind) -> Changed {
        let had_comp = self.composition.take().is_some();
        self.preferred_x = None;
        let sel = self.selection();
        let remaining = self.lines.total_chars().saturating_sub(self.lines.selection_char_len(sel.clone()));
        let capacity = self.max_len.map_or(usize::MAX, |limit| limit.saturating_sub(remaining));
        let norm = normalize_lines(text, Some(capacity));
        let new_text = norm.join("\n");
        let (anchor_before, head_before) = (self.anchor, self.head);
        let (new_end, old_text) = self.lines.replace_range(sel.clone(), norm);
        self.anchor = new_end;
        self.head = new_end;
        self.upstream = false;
        if old_text == new_text {
            self.history.break_group();
            return if had_comp {
                Changed::Text
            } else if (anchor_before, head_before) != (self.anchor, self.head) {
                Changed::Caret
            } else {
                Changed::None
            };
        }
        self.history.record(
            EditDelta {
                start: sel.start,
                old_text,
                new_text,
                anchor_before,
                head_before,
                anchor_after: new_end,
                head_after: new_end,
            },
            group,
        );
        Changed::Text
    }

    fn delete_range(&mut self, range: Range<Pos>, group: GroupKind) -> Changed {
        let had_comp = self.composition.take().is_some();
        self.preferred_x = None;
        let (anchor_before, head_before) = (self.anchor, self.head);
        let (new_end, old_text) = self.lines.replace_range(range.clone(), vec![String::new()]);
        self.anchor = new_end;
        self.head = new_end;
        self.upstream = false;
        if old_text.is_empty() {
            self.history.break_group();
            return if had_comp { Changed::Text } else { Changed::None };
        }
        self.history.record(
            EditDelta {
                start: range.start,
                old_text,
                new_text: String::new(),
                anchor_before,
                head_before,
                anchor_after: new_end,
                head_after: new_end,
            },
            group,
        );
        Changed::Text
    }
}
