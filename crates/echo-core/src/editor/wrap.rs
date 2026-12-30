use crate::editor::buffer::Pos;
use crate::editor::Editor;
use crate::textbox::char_to_byte;
use std::borrow::Cow;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

/// Abstraction over font measurement so soft-wrap logic is tested without Windows.
pub trait TextMeasure {
    fn measure_width(&mut self, text: &str) -> f32;
    fn line_height(&mut self) -> f32;
}

#[derive(Clone, Debug, PartialEq)]
pub struct WrapSlice {
    pub start_col: usize,
    pub end_col: usize,
    pub start_byte: usize,
    pub end_byte: usize,
    pub width: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct VisualRowInfo {
    pub line: usize,
    pub start_col: usize,
    pub end_col: usize,
    pub start_byte: usize,
    pub end_byte: usize,
    pub width: f32,
    pub is_last_in_line: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VisualPos {
    pub row: usize,
    pub x: f32,
}

#[derive(Clone, Debug)]
struct LineWrap {
    id: u64,
    rev: u64,
    comp_hash: u64,
    slices: Vec<WrapSlice>,
    row_start: usize,
}

#[derive(Clone, Debug, Default)]
pub struct WrapLayout {
    width_bits: u32,
    line_h: f32,
    lines: Vec<LineWrap>,
    total_rows: usize,
}

impl WrapLayout {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn total_rows(&self) -> usize {
        self.total_rows
    }

    pub fn line_height(&self) -> f32 {
        self.line_h
    }

    pub fn content_height(&self) -> f32 {
        self.total_rows as f32 * self.line_h
    }

    /// Synchronizes cached line wraps with `editor` for `max_width`, re-wrapping only changed lines.
    pub fn sync(&mut self, editor: &Editor, max_width: f32, measurer: &mut dyn TextMeasure) {
        let w = max_width.max(1.0);
        let lh = measurer.line_height().max(1.0);
        let width_changed = self.width_bits != w.to_bits() || (self.line_h - lh).abs() > f32::EPSILON;
        self.width_bits = w.to_bits();
        self.line_h = lh;

        let new_len = editor.line_count();
        let comp = editor.composition_key();

        if width_changed || self.lines.is_empty() {
            self.lines.clear();
            self.lines.reserve(new_len);
            for i in 0..new_len {
                self.lines.push(build_line_wrap(editor, i, comp, w, measurer));
            }
        } else if self.lines.len() == new_len {
            for (i, line) in self.lines.iter_mut().enumerate() {
                let (id, rev) = editor.line_meta(i);
                let ch = comp_hash_for_line(i, comp);
                if line.id != id || line.rev != rev || line.comp_hash != ch {
                    *line = build_line_wrap(editor, i, comp, w, measurer);
                }
            }
        } else {
            self.reconcile_lines(editor, comp, w, measurer);
        }

        let mut row = 0usize;
        for lw in &mut self.lines {
            lw.row_start = row;
            row += lw.slices.len();
        }
        self.total_rows = row;
    }

    fn reconcile_lines(
        &mut self,
        editor: &Editor,
        comp: Option<(usize, usize, u64)>,
        width: f32,
        measurer: &mut dyn TextMeasure,
    ) {
        let old = std::mem::take(&mut self.lines);
        let old_len = old.len();
        let new_len = editor.line_count();

        let mut prefix = 0usize;
        while prefix < old_len && prefix < new_len {
            let (id, rev) = editor.line_meta(prefix);
            let ch = comp_hash_for_line(prefix, comp);
            if old[prefix].id == id && old[prefix].rev == rev && old[prefix].comp_hash == ch {
                prefix += 1;
            } else {
                break;
            }
        }

        let mut suffix = 0usize;
        while prefix + suffix < old_len && prefix + suffix < new_len {
            let oi = old_len - 1 - suffix;
            let ni = new_len - 1 - suffix;
            let (id, rev) = editor.line_meta(ni);
            let ch = comp_hash_for_line(ni, comp);
            if old[oi].id == id && old[oi].rev == rev && old[oi].comp_hash == ch {
                suffix += 1;
            } else {
                break;
            }
        }

        let mut iter = old.into_iter();
        let mut new_lines = Vec::with_capacity(new_len);
        for _ in 0..prefix {
            if let Some(lw) = iter.next() {
                new_lines.push(lw);
            }
        }

        let mid_old_count = old_len.saturating_sub(prefix + suffix);
        let mut mid_map: HashMap<u64, LineWrap> = HashMap::with_capacity(mid_old_count);
        for _ in 0..mid_old_count {
            if let Some(lw) = iter.next() {
                mid_map.insert(lw.id, lw);
            }
        }

        for i in prefix..(new_len - suffix) {
            let (id, rev) = editor.line_meta(i);
            let ch = comp_hash_for_line(i, comp);
            if let Some(lw) = mid_map.remove(&id).filter(|lw| lw.rev == rev && lw.comp_hash == ch) {
                new_lines.push(lw);
            } else {
                new_lines.push(build_line_wrap(editor, i, comp, width, measurer));
            }
        }

        new_lines.extend(iter);
        self.lines = new_lines;
    }

    pub fn row_info(&self, visual_row: usize) -> Option<VisualRowInfo> {
        if visual_row >= self.total_rows || self.lines.is_empty() {
            return None;
        }
        let line = self.lines.partition_point(|l| l.row_start <= visual_row).saturating_sub(1);
        let lw = self.lines.get(line)?;
        let local = visual_row.saturating_sub(lw.row_start);
        let slice = lw.slices.get(local)?;
        Some(VisualRowInfo {
            line,
            start_col: slice.start_col,
            end_col: slice.end_col,
            start_byte: slice.start_byte,
            end_byte: slice.end_byte,
            width: slice.width,
            is_last_in_line: local + 1 == lw.slices.len(),
        })
    }

    pub fn line_visual_range(&self, line: usize) -> Range<usize> {
        let Some(lw) = self.lines.get(line) else {
            return 0..0;
        };
        lw.row_start..(lw.row_start + lw.slices.len())
    }

    pub fn visual_row_for_pos(&self, pos: Pos, upstream: bool) -> usize {
        let Some(lw) = self.lines.get(pos.line.min(self.lines.len().saturating_sub(1))) else {
            return 0;
        };
        let (idx, _) = slice_for_col(&lw.slices, pos.col, upstream);
        lw.row_start + idx
    }

    pub fn pos_to_visual(
        &self,
        pos: Pos,
        upstream: bool,
        line_text: &str,
        measurer: &mut dyn TextMeasure,
    ) -> VisualPos {
        let Some(lw) = self.lines.get(pos.line.min(self.lines.len().saturating_sub(1))) else {
            return VisualPos::default();
        };
        let (idx, slice) = slice_for_col(&lw.slices, pos.col, upstream);
        let col = pos.col.clamp(slice.start_col, slice.end_col);
        let byte = char_to_byte(line_text, col);
        let x = if byte <= slice.start_byte { 0.0 } else { measurer.measure_width(&line_text[slice.start_byte..byte]) };
        VisualPos { row: lw.row_start + idx, x }
    }

    pub fn visual_to_pos<'a>(
        &self,
        visual_row: usize,
        x: f32,
        line_text_fn: impl FnOnce(usize) -> Cow<'a, str>,
        measurer: &mut dyn TextMeasure,
    ) -> (Pos, bool) {
        if self.total_rows == 0 {
            return (Pos::default(), false);
        }
        let target = visual_row.min(self.total_rows - 1);
        let Some(info) = self.row_info(target) else {
            return (Pos::default(), false);
        };
        let line_str = line_text_fn(info.line);
        let row_str = &line_str[info.start_byte..info.end_byte];
        if x <= 0.0 || row_str.is_empty() {
            return (Pos::new(info.line, info.start_col), false);
        }
        if x >= info.width {
            return (Pos::new(info.line, info.end_col), !info.is_last_in_line);
        }

        let mut boundaries: Vec<(usize, usize)> = Vec::new();
        let mut col = info.start_col;
        boundaries.push((0, col));
        for g in row_str.graphemes(true) {
            col += g.chars().count();
            let byte = boundaries.last().map_or(0, |&(b, _)| b) + g.len();
            boundaries.push((byte, col));
        }

        // Binary search for largest boundary <= x.
        let mut lo = 0usize;
        let mut hi = boundaries.len() - 1;
        let mut left_idx = 0usize;
        let mut left_w = 0.0f32;
        while lo <= hi {
            let mid = lo + (hi - lo) / 2;
            let w = if mid == 0 { 0.0 } else { measurer.measure_width(&row_str[..boundaries[mid].0]) };
            if w <= x {
                left_idx = mid;
                left_w = w;
                lo = mid + 1;
            } else if mid == 0 {
                break;
            } else {
                hi = mid - 1;
            }
        }

        if left_idx + 1 >= boundaries.len() {
            let end_col = info.end_col;
            return (Pos::new(info.line, end_col), !info.is_last_in_line);
        }
        let right_idx = left_idx + 1;
        let right_w = measurer.measure_width(&row_str[..boundaries[right_idx].0]);
        let chosen = if x - left_w <= right_w - x { boundaries[left_idx].1 } else { boundaries[right_idx].1 };
        let upstream = !info.is_last_in_line && chosen == info.end_col;
        (Pos::new(info.line, chosen), upstream)
    }
}

fn slice_for_col(slices: &[WrapSlice], col: usize, upstream: bool) -> (usize, &WrapSlice) {
    let last = slices.len().saturating_sub(1);
    for (idx, s) in slices.iter().enumerate() {
        let is_last = idx == last;
        if (upstream && col == s.end_col && !is_last) || col < s.end_col || is_last {
            return (idx, s);
        }
    }
    (0, &slices[0])
}

fn comp_hash_for_line(line: usize, comp: Option<(usize, usize, u64)>) -> u64 {
    match comp {
        Some((comp_line, col, text_hash)) if comp_line == line => {
            let mut h = std::collections::hash_map::DefaultHasher::new();
            col.hash(&mut h);
            text_hash.hash(&mut h);
            h.finish() | (1 << 63)
        }
        _ => 0,
    }
}

fn build_line_wrap(
    editor: &Editor,
    line: usize,
    comp: Option<(usize, usize, u64)>,
    max_width: f32,
    measurer: &mut dyn TextMeasure,
) -> LineWrap {
    let (id, rev) = editor.line_meta(line);
    let comp_hash = comp_hash_for_line(line, comp);
    let text = editor.display_line(line);
    let slices = wrap_line(&text, max_width, measurer);
    LineWrap { id, rev, comp_hash, slices, row_start: 0 }
}

#[derive(Clone, Copy)]
struct GraphemeBoundary {
    byte: usize,
    col: usize,
    is_ws: bool,
}

fn wrap_line(text: &str, max_width: f32, measurer: &mut dyn TextMeasure) -> Vec<WrapSlice> {
    if text.is_empty() {
        return vec![WrapSlice { start_col: 0, end_col: 0, start_byte: 0, end_byte: 0, width: 0.0 }];
    }
    let full_w = measurer.measure_width(text);
    if full_w <= max_width {
        return vec![WrapSlice {
            start_col: 0,
            end_col: text.chars().count(),
            start_byte: 0,
            end_byte: text.len(),
            width: full_w,
        }];
    }

    let mut bounds = Vec::new();
    let mut col = 0usize;
    let mut byte = 0usize;
    for g in text.graphemes(true) {
        let is_ws = g.chars().all(char::is_whitespace);
        bounds.push(GraphemeBoundary { byte, col, is_ws });
        byte += g.len();
        col += g.chars().count();
    }
    let g_count = bounds.len();
    bounds.push(GraphemeBoundary { byte: text.len(), col, is_ws: false });

    let mut slices = Vec::new();
    let mut g_start = 0usize;
    while g_start < g_count {
        let start_b = bounds[g_start].byte;
        let rem = &text[start_b..];
        let rem_w = measurer.measure_width(rem);
        if rem_w <= max_width {
            slices.push(WrapSlice {
                start_col: bounds[g_start].col,
                end_col: bounds[g_count].col,
                start_byte: start_b,
                end_byte: text.len(),
                width: rem_w,
            });
            break;
        }

        let mut best = g_start + 1;
        let mut lo = g_start + 2;
        let mut hi = g_count.saturating_sub(1);
        while lo <= hi {
            let mid = lo + (hi - lo) / 2;
            let w = measurer.measure_width(&text[start_b..bounds[mid].byte]);
            if w <= max_width {
                best = mid;
                lo = mid + 1;
            } else {
                hi = mid - 1;
            }
        }

        let break_g = find_word_break(&bounds, g_start, best).unwrap_or(best);
        let end_b = bounds[break_g].byte;
        let width = measurer.measure_width(&text[start_b..end_b]);
        slices.push(WrapSlice {
            start_col: bounds[g_start].col,
            end_col: bounds[break_g].col,
            start_byte: start_b,
            end_byte: end_b,
            width,
        });
        g_start = break_g;
    }

    if slices.is_empty() {
        slices.push(WrapSlice { start_col: 0, end_col: 0, start_byte: 0, end_byte: 0, width: 0.0 });
    }
    slices
}

fn find_word_break(bounds: &[GraphemeBoundary], g_start: usize, best: usize) -> Option<usize> {
    let mut k = best;
    while k > g_start + 1 {
        if bounds[k - 1].is_ws && bounds[g_start..(k - 1)].iter().any(|b| !b.is_ws) {
            return Some(k);
        }
        k -= 1;
    }
    None
}
