//! A copied text as it is read in the window: its lines, links and the piece that is selected.
//! The text itself is never changed; every place is a byte offset into it.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

use super::links;
use crate::editor::word_range_col;
use crate::textbox::char_to_byte;

/// A double click looks for the ends of a word this far, bytes.
const WORD_REACH: usize = 1024;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Grain {
    #[default]
    Char,
    Word,
    Line,
}

#[derive(Debug, Default)]
pub struct Reader {
    key: Option<u64>,
    text: String,
    /// Only the beginning of the text is here.
    partial: bool,
    links: Vec<Range<usize>>,
    /// Without line breaks; a space a line was wrapped at stays at its end.
    rows: Vec<Range<usize>>,
    /// The width the rows are for.
    width: Option<f32>,
    /// What the press took: the selection grows from it.
    base: Range<usize>,
    selection: Range<usize>,
    grain: Grain,
}

/// How a piece of the text is drawn: everything keeps its place, nothing breaks the line.
pub fn drawn(piece: &str) -> String {
    let mut out = String::with_capacity(piece.len());
    for c in piece.chars() {
        match c {
            '\t' => out.push_str("    "),
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') => out.push(' '),
            c => out.push(c),
        }
    }
    out
}

impl Reader {
    /// Shows a text. The same one again keeps its selection. True when it is another one.
    pub fn show(&mut self, shown: Option<(u64, &str, bool)>) -> bool {
        if self.key == shown.map(|s| s.0) {
            return false;
        }
        *self = Reader::default();
        if let Some((key, text, partial)) = shown {
            (self.key, self.partial) = (Some(key), partial);
            self.put(text.to_string());
        }
        true
    }

    fn put(&mut self, text: String) {
        self.links = links::find(&text);
        self.text = text;
        self.width = None;
    }

    /// The whole text came after its beginning.
    pub fn complete(&mut self, key: u64, text: String) -> bool {
        let ours = self.key == Some(key) && self.partial && text.starts_with(&self.text);
        if ours {
            self.partial = false;
            self.put(text);
        }
        ours
    }

    pub fn key(&self) -> Option<u64> {
        self.key
    }

    pub fn is_partial(&self) -> bool {
        self.partial
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn rows(&self) -> &[Range<usize>] {
        &self.rows
    }

    /// Breaks the text into lines no wider than `width`, words whole where they can be. `advance`
    /// is the width of one character: a long text is measured without laying it out.
    pub fn wrap(&mut self, width: f32, mut advance: impl FnMut(char) -> f32) {
        if self.width == Some(width) {
            return;
        }
        self.width = Some(width);
        self.rows.clear();
        let mut from = 0;
        for line in self.text.split_inclusive('\n') {
            let whole = line.strip_suffix('\n').map_or(line, |l| l.strip_suffix('\r').unwrap_or(l));
            wrap_line(whole, from, width, &mut advance, &mut self.rows);
            from += line.len();
        }
        if self.text.is_empty() || self.text.ends_with('\n') {
            self.rows.push(from..from);
        }
    }

    /// The caret place nearest to `x` in a row; `measure` gives the width of a drawn piece.
    pub fn place(&self, row: usize, x: f32, mut measure: impl FnMut(&str) -> f32) -> usize {
        let Some(row) = self.rows.get(row.min(self.rows.len().saturating_sub(1))) else { return 0 };
        let text = &self.text[row.clone()];
        let marks: Vec<usize> = text.grapheme_indices(true).map(|(i, _)| i).chain([text.len()]).collect();
        let mut width = |mark: usize| measure(&text[..marks[mark]]);
        // The last mark at or before `x`, then the nearer of the two around it.
        let (mut low, mut high) = (0, marks.len());
        while low + 1 < high {
            let mid = (low + high) / 2;
            if width(mid) <= x {
                low = mid
            } else {
                high = mid
            }
        }
        let next = (low + 1).min(marks.len() - 1);
        let near = if x - width(low) > width(next) - x { next } else { low };
        row.start + marks[near]
    }

    fn line_at(&self, at: usize) -> Range<usize> {
        let start = self.text[..at].rfind('\n').map_or(0, |i| i + 1);
        let end = self.text[at..].find('\n').map_or(self.text.len(), |i| at + i);
        start..end
    }

    /// What a double or a triple click takes at `at`.
    fn unit(&self, at: usize) -> Range<usize> {
        match self.grain {
            Grain::Char => at..at,
            Grain::Line => {
                let line = self.line_at(at);
                let text = &self.text[line.clone()];
                line.start..line.end - usize::from(text.ends_with('\r'))
            }
            Grain::Word => {
                let line = self.line_at(at);
                let mut from = line.start.max(at.saturating_sub(WORD_REACH));
                let mut to = line.end.min(at + WORD_REACH);
                while !self.text.is_char_boundary(from) {
                    from += 1;
                }
                while !self.text.is_char_boundary(to) {
                    to -= 1;
                }
                let near = &self.text[from..to];
                let near = near.strip_suffix('\r').unwrap_or(near);
                let word = word_range_col(near, self.text[from..at].chars().count());
                from + char_to_byte(near, word.start)..from + char_to_byte(near, word.end)
            }
        }
    }

    /// The button went down at `at` for the `count`th time in a row.
    pub fn press(&mut self, at: usize, count: u8, extend: bool) {
        if extend {
            return self.reach(at);
        }
        self.grain = match count {
            2 => Grain::Word,
            3 => Grain::Line,
            _ => Grain::Char,
        };
        self.base = self.unit(at);
        self.selection = self.base.clone();
    }

    /// The selection now goes from where it began to `at`.
    pub fn reach(&mut self, at: usize) {
        let unit = self.unit(at);
        self.selection = self.base.start.min(unit.start)..self.base.end.max(unit.end);
    }

    pub fn select_all(&mut self) {
        self.grain = Grain::Char;
        self.base = 0..0;
        self.selection = 0..self.text.len();
    }

    pub fn clear(&mut self) {
        self.selection = 0..0;
        self.base = 0..0;
        self.grain = Grain::Char;
    }

    pub fn selection(&self) -> Range<usize> {
        self.selection.clone()
    }

    /// Exactly the characters of the original.
    pub fn selected(&self) -> &str {
        &self.text[self.selection.clone()]
    }

    /// The links that touch `piece`, by number.
    pub fn links_in(&self, piece: Range<usize>) -> impl Iterator<Item = (usize, Range<usize>)> + '_ {
        let first = self.links.partition_point(|l| l.end <= piece.start);
        let rest = self.links[first..].iter().enumerate().take_while(move |(_, l)| l.start < piece.end);
        rest.map(move |(i, l)| (first + i, l.clone()))
    }

    /// What the link opens.
    pub fn target(&self, link: usize) -> String {
        self.links.get(link).map(|l| links::target(&self.text[l.clone()])).unwrap_or_default()
    }
}

fn wrap_line(line: &str, from: usize, width: f32, advance: &mut impl FnMut(char) -> f32, out: &mut Vec<Range<usize>>) {
    let (mut start, mut x) = (0, 0.0);
    // After the last space of the row, and how wide the row is up to there.
    let mut space: Option<(usize, f32)> = None;
    for (i, c) in line.char_indices() {
        let w = advance(c);
        if c.is_whitespace() {
            // Spaces hang over the edge instead of beginning the next row.
            x += w;
            space = Some((i + c.len_utf8(), x));
            continue;
        }
        if x + w > width && i > start {
            let (cut, before) = match space {
                Some(space) => space,
                None => {
                    // Not in the middle of an emoji or a letter with its accent.
                    let tail = &line[start..];
                    let cut = tail.grapheme_indices(true).map(|(g, _)| g + start).take_while(|g| *g <= i).last();
                    match cut.filter(|c| *c > start) {
                        Some(cut) => (cut, line[start..cut].chars().map(&mut *advance).sum()),
                        None => {
                            x += w;
                            continue;
                        }
                    }
                }
            };
            out.push(from + start..from + cut);
            (start, x, space) = (cut, (x - before).max(0.0), None);
        }
        x += w;
    }
    out.push(from + start..from + line.len());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reader(text: &str, chars: usize) -> Reader {
        let mut r = Reader::default();
        assert!(r.show(Some((1, text, false))));
        r.wrap(chars as f32, |c| if c == '\t' { 4.0 } else { 1.0 });
        r
    }

    fn rows(r: &Reader) -> Vec<&str> {
        r.rows().iter().map(|row| &r.text()[row.clone()]).collect()
    }

    fn measure(s: &str) -> f32 {
        drawn(s).chars().count() as f32
    }

    #[test]
    fn words_stay_whole_and_nothing_is_lost() {
        let r = reader("one two  three\r\n\r\nabcdefghijkl  \n", 8);
        assert_eq!(rows(&r), ["one two  ", "three", "", "abcdefgh", "ijkl  ", ""]);
        assert_eq!(rows(&reader("", 8)), [""]);
        assert_eq!(rows(&reader("a\tb", 80)), ["a\tb"]);
        // A family is one sign, however many characters it has.
        let family = "👨‍👩‍👧";
        let r = reader(&family.repeat(3), 7);
        assert_eq!(rows(&r), [family, family, family]);
        assert_eq!(rows(&reader(&family.repeat(2), 2)), [family, family], "wider than the row");
    }

    #[test]
    fn the_selection_is_the_original_text() {
        let text = "  перший рядок, що переноситься\r\n\tдругий 👩‍💻 з табом\n\nкінець";
        let mut r = reader(text, 10);
        let last = r.rows().len() - 1;
        let start = r.place(0, 0.0, measure);
        r.press(start, 1, false);
        let end = r.place(last, 99.0, measure);
        r.reach(end);
        assert_eq!(r.selected(), text);
        // Backwards, from the middle of one row to the middle of another.
        let at = |r: &Reader, row: usize, x: f32| r.place(row, x, measure);
        let (a, b) = (at(&r, 2, 3.1), at(&r, 0, 2.0));
        r.press(a, 1, false);
        r.reach(b);
        assert_eq!(r.selected(), &text[b..a]);
        assert!(!r.selected().contains('\n'), "a wrapped line has no break of its own");
        r.clear();
        assert_eq!(r.selected(), "");
        r.select_all();
        assert_eq!(r.selected(), text);
        // A tab is four wide: its nearer side counts.
        let tab = r.rows().iter().position(|row| text[row.clone()].starts_with('\t')).unwrap();
        let start = r.rows()[tab].start;
        assert_eq!([1.0, 3.0].map(|x| at(&r, tab, x) - start), [0, 1]);
    }

    #[test]
    fn clicks_take_words_and_lines_and_shift_extends() {
        let text = "one two, three\r\nfour five";
        let mut r = reader(text, 6);
        r.press(5, 2, false);
        assert_eq!(r.selected(), "two");
        r.reach(11);
        assert_eq!(r.selected(), "two, three");
        r.reach(1);
        assert_eq!(r.selected(), "one two");
        r.press(9, 3, false);
        assert_eq!(r.selected(), "one two, three", "the whole line, not its row or its break");
        r.reach(18);
        assert_eq!(r.selected(), text);
        r.press(4, 1, false);
        assert_eq!(r.selected(), "");
        r.press(7, 1, true);
        assert_eq!(r.selected(), "two");
        r.press(0, 1, true);
        assert_eq!(r.selected(), "one ", "still from where it began");
        r.press(text.len(), 2, false);
        assert_eq!(r.selected(), "five");
    }

    #[test]
    fn the_same_text_keeps_its_selection_and_another_one_drops_it() {
        let mut r = reader("some text", 9);
        r.select_all();
        assert!(!r.show(Some((1, "some text", false))));
        assert_eq!(r.selected(), "some text");
        assert!(r.show(Some((2, "other", true))) && r.selected().is_empty());
        r.press(1, 1, false);
        r.reach(3);
        assert!(!r.complete(1, "other one".into()) && r.is_partial());
        assert!(r.complete(2, "other https://a.com".into()) && !r.is_partial());
        assert_eq!((r.selected(), r.links_in(0..99).count()), ("th", 1));
        assert!(r.show(None) && r.text().is_empty());
    }

    #[test]
    fn a_wrapped_link_is_one_link() {
        let r = reader("see https://a.com/long/path?x=1&y=2 now", 12);
        let touched: Vec<usize> = r.rows().iter().flat_map(|row| r.links_in(row.clone())).map(|l| l.0).collect();
        assert!(touched.len() >= 3 && touched.iter().all(|l| *l == 0));
        assert_eq!(r.target(0), "https://a.com/long/path?x=1&y=2");
        assert_eq!(r.links_in(0..4).count(), 0);
    }

    #[test]
    fn a_long_text_is_laid_out_in_one_pass() {
        let line = "слово https://a.com/x word\t".repeat(40_000);
        let start = std::time::Instant::now();
        let mut r = reader(&line, 60);
        r.select_all();
        assert_eq!(r.selected().len(), line.len());
        assert!(r.rows().len() > 10_000 && start.elapsed().as_secs() < 5);
    }
}
