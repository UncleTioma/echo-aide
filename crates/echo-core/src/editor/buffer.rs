use crate::textbox::char_to_byte;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

/// Line-column position in Unicode scalar offsets within a line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Pos {
    pub line: usize,
    pub col: usize,
}

impl Pos {
    pub const fn new(line: usize, col: usize) -> Self {
        Self { line, col }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Line {
    pub id: u64,
    pub rev: u64,
    pub text: String,
    pub char_len: usize,
}

/// Gap buffer of logical lines; invariant: at least one line is always present.
#[derive(Clone, Debug)]
pub(crate) struct GapLines {
    before: Vec<Line>,
    /// Stored in reverse order so `after.last()` is the line right after the gap.
    after: Vec<Line>,
    next_id: u64,
    next_rev: u64,
    total_chars: usize,
}

impl Default for GapLines {
    fn default() -> Self {
        Self::new()
    }
}

impl GapLines {
    pub fn new() -> Self {
        Self {
            before: vec![Line { id: 1, rev: 1, text: String::new(), char_len: 0 }],
            after: Vec::new(),
            next_id: 2,
            next_rev: 2,
            total_chars: 0,
        }
    }

    pub fn from_text(text: &str) -> Self {
        let raw = normalize_lines(text, None);
        let mut before = Vec::with_capacity(raw.len());
        let mut next_id = 1u64;
        let mut total_chars = raw.len().saturating_sub(1);
        for s in raw {
            let char_len = s.chars().count();
            total_chars += char_len;
            before.push(Line { id: next_id, rev: 1, text: s, char_len });
            next_id += 1;
        }
        Self { before, after: Vec::new(), next_id, next_rev: 2, total_chars }
    }

    pub fn line_count(&self) -> usize {
        self.before.len() + self.after.len()
    }

    pub fn total_chars(&self) -> usize {
        self.total_chars
    }

    pub fn line(&self, idx: usize) -> Option<&Line> {
        if idx < self.before.len() {
            self.before.get(idx)
        } else {
            let tail = idx - self.before.len();
            self.after.len().checked_sub(1 + tail).and_then(|i| self.after.get(i))
        }
    }

    pub fn line_str(&self, idx: usize) -> &str {
        self.line(idx).map_or("", |l| l.text.as_str())
    }

    pub fn line_len(&self, idx: usize) -> usize {
        self.line(idx).map_or(0, |l| l.char_len)
    }

    pub fn line_meta(&self, idx: usize) -> (u64, u64) {
        self.line(idx).map_or((0, 0), |l| (l.id, l.rev))
    }

    pub fn clamp_pos(&self, pos: Pos) -> Pos {
        let last_line = self.line_count().saturating_sub(1);
        let line = pos.line.min(last_line);
        let col = pos.col.min(self.line_len(line));
        Pos::new(line, col)
    }

    pub fn selection_char_len(&self, range: Range<Pos>) -> usize {
        let start = self.clamp_pos(range.start);
        let end = self.clamp_pos(range.end);
        if start >= end {
            return 0;
        }
        if start.line == end.line {
            return end.col - start.col;
        }
        let mut total = self.line_len(start.line) - start.col + 1;
        for l in (start.line + 1)..end.line {
            total += self.line_len(l) + 1;
        }
        total + end.col
    }

    pub fn pos_to_offset(&self, pos: Pos) -> usize {
        let pos = self.clamp_pos(pos);
        let mut off = 0usize;
        for l in 0..pos.line {
            off += self.line_len(l) + 1;
        }
        off + pos.col
    }

    pub fn offset_to_pos(&self, mut offset: usize) -> Pos {
        let count = self.line_count();
        for l in 0..count {
            let len = self.line_len(l);
            if offset <= len {
                return Pos::new(l, offset);
            }
            offset -= len + 1;
        }
        let last = count.saturating_sub(1);
        Pos::new(last, self.line_len(last))
    }

    pub fn text(&self) -> String {
        let mut out = String::with_capacity(self.total_chars + self.line_count());
        for (i, line) in self.before.iter().chain(self.after.iter().rev()).enumerate() {
            if i > 0 {
                out.push('\n');
            }
            out.push_str(&line.text);
        }
        out
    }

    pub fn slice_range(&self, range: Range<Pos>) -> String {
        let start = self.clamp_pos(range.start);
        let end = self.clamp_pos(range.end);
        if start >= end {
            return String::new();
        }
        if start.line == end.line {
            let s = self.line_str(start.line);
            return s[char_to_byte(s, start.col)..char_to_byte(s, end.col)].to_owned();
        }
        let mut out = String::new();
        let first = self.line_str(start.line);
        out.push_str(&first[char_to_byte(first, start.col)..]);
        for l in (start.line + 1)..end.line {
            out.push('\n');
            out.push_str(self.line_str(l));
        }
        out.push('\n');
        let last = self.line_str(end.line);
        out.push_str(&last[..char_to_byte(last, end.col)]);
        out
    }

    /// Replaces `range` with `norm_lines` (must be non-empty) and returns `(new_end, old_text)`.
    pub fn replace_range(&mut self, range: Range<Pos>, norm_lines: Vec<String>) -> (Pos, String) {
        let start = self.clamp_pos(range.start);
        let end = self.clamp_pos(range.end);
        let (start, end) = if start <= end { (start, end) } else { (end, start) };
        let norm_lines = if norm_lines.is_empty() { vec![String::new()] } else { norm_lines };
        if start == end && norm_lines.len() == 1 && norm_lines[0].is_empty() {
            return (start, String::new());
        }

        self.move_gap(start.line);
        let remove_count = end.line - start.line + 1;
        let mut old_text = String::new();
        let mut prefix = String::new();
        let mut suffix = String::new();
        let mut first_id = 0u64;
        let mut last_id = 0u64;
        let mut removed_chars = remove_count.saturating_sub(1);

        for idx in 0..remove_count {
            let Some(line) = self.after.pop() else { break };
            removed_chars += line.char_len;
            if idx == 0 {
                first_id = line.id;
                let b0 = char_to_byte(&line.text, start.col);
                prefix.push_str(&line.text[..b0]);
                if remove_count == 1 {
                    let b1 = char_to_byte(&line.text, end.col);
                    old_text.push_str(&line.text[b0..b1]);
                    suffix.push_str(&line.text[b1..]);
                } else {
                    old_text.push_str(&line.text[b0..]);
                }
            } else if idx + 1 == remove_count {
                last_id = line.id;
                let b1 = char_to_byte(&line.text, end.col);
                old_text.push('\n');
                old_text.push_str(&line.text[..b1]);
                suffix.push_str(&line.text[b1..]);
            } else {
                old_text.push('\n');
                old_text.push_str(&line.text);
            }
        }

        let rev = self.alloc_rev();
        let mut added_chars = norm_lines.len().saturating_sub(1);
        let new_end = if norm_lines.len() == 1 {
            let mut text = prefix;
            let mid_chars = norm_lines[0].chars().count();
            text.push_str(&norm_lines[0]);
            text.push_str(&suffix);
            let char_len = text.chars().count();
            added_chars += char_len;
            let id = if first_id != 0 { first_id } else { self.alloc_id() };
            self.before.push(Line { id, rev, text, char_len });
            Pos::new(start.line, start.col + mid_chars)
        } else {
            let last_idx = norm_lines.len() - 1;
            let last_mid_chars = norm_lines[last_idx].chars().count();
            let mut iter = norm_lines.into_iter().enumerate();
            if let Some((_, first_mid)) = iter.next() {
                let mut text = prefix;
                text.push_str(&first_mid);
                let char_len = text.chars().count();
                added_chars += char_len;
                let id = if first_id != 0 { first_id } else { self.alloc_id() };
                self.before.push(Line { id, rev, text, char_len });
            }
            for (i, mut seg) in iter {
                let id = if i == last_idx && last_id != 0 {
                    seg.push_str(&suffix);
                    last_id
                } else {
                    if i == last_idx {
                        seg.push_str(&suffix);
                    }
                    self.alloc_id()
                };
                let char_len = seg.chars().count();
                added_chars += char_len;
                self.before.push(Line { id, rev, text: seg, char_len });
            }
            Pos::new(start.line + last_idx, last_mid_chars)
        };

        self.total_chars = self.total_chars.saturating_sub(removed_chars) + added_chars;
        (new_end, old_text)
    }

    fn move_gap(&mut self, idx: usize) {
        let idx = idx.min(self.line_count());
        while self.before.len() < idx {
            if let Some(line) = self.after.pop() {
                self.before.push(line);
            } else {
                break;
            }
        }
        while self.before.len() > idx {
            if let Some(line) = self.before.pop() {
                self.after.push(line);
            } else {
                break;
            }
        }
    }

    fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn alloc_rev(&mut self) -> u64 {
        let rev = self.next_rev;
        self.next_rev += 1;
        rev
    }
}

/// Normalizes `\r\n`, `\r`, `\u{2028}`, `\u{2029}` to line breaks, preserves `\t`, strips other control chars.
pub(crate) fn normalize_lines(text: &str, max_chars: Option<usize>) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    let mut remaining = max_chars.unwrap_or(usize::MAX);
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if remaining == 0 {
            break;
        }
        if ch == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            lines.push(std::mem::take(&mut cur));
            remaining -= 1;
        } else if ch == '\n' || ch == '\u{2028}' || ch == '\u{2029}' {
            lines.push(std::mem::take(&mut cur));
            remaining -= 1;
        } else if ch == '\t' || !ch.is_control() {
            cur.push(ch);
            remaining -= 1;
        }
    }
    lines.push(cur);
    lines
}

/// Strips line breaks and control characters for single-line IME preedit text.
pub(crate) fn normalize_inline(text: &str) -> String {
    text.chars().filter(|ch| (*ch == '\t' || !ch.is_control()) && *ch != '\u{2028}' && *ch != '\u{2029}').collect()
}

pub(crate) fn advance_pos(start: Pos, text: &str) -> Pos {
    let mut lines = 0usize;
    let mut last_cols = 0usize;
    for ch in text.chars() {
        if ch == '\n' {
            lines += 1;
            last_cols = 0;
        } else {
            last_cols += 1;
        }
    }
    if lines == 0 {
        Pos::new(start.line, start.col + last_cols)
    } else {
        Pos::new(start.line + lines, last_cols)
    }
}

pub(crate) fn snap_to_grapheme(line: &str, col: usize) -> usize {
    let mut cur = 0usize;
    for g in line.graphemes(true) {
        let len = g.chars().count();
        if col < cur + len {
            return cur;
        }
        cur += len;
    }
    cur
}

pub(crate) fn prev_grapheme_col(line: &str, col: usize) -> usize {
    let mut cur = 0usize;
    let mut prev = 0usize;
    for g in line.graphemes(true) {
        let len = g.chars().count();
        if cur >= col {
            break;
        }
        prev = cur;
        cur += len;
        if cur >= col {
            return prev;
        }
    }
    prev
}

pub(crate) fn next_grapheme_col(line: &str, col: usize) -> usize {
    let mut cur = 0usize;
    for g in line.graphemes(true) {
        let len = g.chars().count();
        cur += len;
        if cur > col {
            return cur;
        }
    }
    cur
}

fn grapheme_runs(line: &str) -> Vec<(usize, usize, bool)> {
    let mut out = Vec::new();
    let mut col = 0usize;
    for g in line.graphemes(true) {
        let len = g.chars().count();
        let is_word = g.chars().any(char::is_alphanumeric);
        out.push((col, col + len, is_word));
        col += len;
    }
    out
}

pub(crate) fn word_start_col(line: &str, col: usize) -> usize {
    let runs = grapheme_runs(line);
    let mut idx = runs.partition_point(|&(start, _, _)| start < col);
    while idx > 0 && !runs[idx - 1].2 {
        idx -= 1;
    }
    while idx > 0 && runs[idx - 1].2 {
        idx -= 1;
    }
    runs.get(idx).map_or(0, |&(start, _, _)| start)
}

pub(crate) fn next_word_col(line: &str, col: usize) -> usize {
    let runs = grapheme_runs(line);
    let mut idx = runs.partition_point(|&(_, end, _)| end <= col);
    while idx < runs.len() && runs[idx].2 {
        idx += 1;
    }
    while idx < runs.len() && !runs[idx].2 {
        idx += 1;
    }
    runs.get(idx).map_or_else(|| runs.last().map_or(0, |&(_, end, _)| end), |&(start, _, _)| start)
}

pub(crate) fn word_range_col(line: &str, col: usize) -> Range<usize> {
    let runs = grapheme_runs(line);
    if runs.is_empty() {
        return 0..0;
    }
    let idx = runs.partition_point(|&(_, end, _)| end <= col).min(runs.len() - 1);
    let target_word = runs[idx].2;
    let mut lo = idx;
    while lo > 0 && runs[lo - 1].2 == target_word {
        lo -= 1;
    }
    let mut hi = idx + 1;
    while hi < runs.len() && runs[hi].2 == target_word {
        hi += 1;
    }
    runs[lo].0..runs[hi - 1].1
}
