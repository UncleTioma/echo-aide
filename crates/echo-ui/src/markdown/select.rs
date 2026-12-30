//! Mouse selection over the laid-out text of a document. Formulas and labels are not selectable.

use super::Markdown;
use crate::canvas::TextStyle;
use crate::geom::{Point, Rect};

/// One drawn piece of selectable text.
#[derive(Clone, Debug)]
pub(crate) struct Run {
    pub rect: Rect,
    pub text: String,
    pub style: TextStyle,
    /// Runs of one paragraph, table cell or code line share it.
    pub flow: u32,
    /// What joins this run to the previous one when the line wrapped.
    pub wrap: &'static str,
}

/// A caret place: a run and a byte offset on a character boundary inside it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct TextPos {
    run: usize,
    byte: usize,
}

fn same_line(a: &Rect, b: &Rect) -> bool {
    (a.y - b.y).abs() < 2.0
}

/// What the copied text gets between two neighbouring runs.
fn joint(before: &Run, after: &Run) -> &'static str {
    if before.flow != after.flow {
        return if same_line(&before.rect, &after.rect) { "\t" } else { "\n" };
    }
    if !same_line(&before.rect, &after.rect) {
        return after.wrap;
    }
    let spaced = before.text.ends_with(char::is_whitespace) || after.text.starts_with(char::is_whitespace);
    if !spaced && after.rect.x - before.rect.right() > 1.0 {
        " "
    } else {
        ""
    }
}

impl Markdown {
    fn runs(&self) -> &[Run] {
        self.cached.as_ref().map_or(&[], |c| &c.runs)
    }

    /// The caret place nearest to `at`, given relative to the document origin. `width` measures text.
    pub fn pos_at(&self, at: Point, mut width: impl FnMut(&str, &TextStyle) -> f32) -> Option<TextPos> {
        let distance = |r: &Rect| {
            let dy = (r.y - at.y).max(at.y - r.bottom()).max(0.0);
            let dx = (r.x - at.x).max(at.x - r.right()).max(0.0);
            (dy, dx)
        };
        let (run, found) = self.runs().iter().enumerate().min_by(|a, b| {
            let (a, b) = (distance(&a.1.rect), distance(&b.1.rect));
            a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
        })?;
        let x = at.x - found.rect.x;
        let (mut byte, mut left) = (0, 0.0);
        for (i, c) in found.text.char_indices() {
            let end = i + c.len_utf8();
            let right = width(&found.text[..end], &found.style);
            if x < (left + right) / 2.0 {
                break;
            }
            (byte, left) = (end, right);
        }
        Some(TextPos { run, byte })
    }

    /// The parts of the runs between two places, in reading order.
    fn covered(&self, a: TextPos, b: TextPos) -> impl Iterator<Item = (&Run, usize, usize)> {
        let (from, to) = (a.min(b), a.max(b));
        let runs = self.runs();
        let end = (to.run + 1).min(runs.len());
        (from.run.min(end)..end).map(move |i| {
            let run = &runs[i];
            let cut = |byte: usize| {
                let mut byte = byte.min(run.text.len());
                while !run.text.is_char_boundary(byte) {
                    byte -= 1;
                }
                byte
            };
            let start = if i == from.run { cut(from.byte) } else { 0 };
            let stop = if i == to.run { cut(to.byte) } else { run.text.len() };
            (run, start, stop.max(start))
        })
    }

    /// The laid-out document without its marks, as copying all of it gives.
    pub fn plain_text(&self) -> String {
        self.selected_text(TextPos { run: 0, byte: 0 }, TextPos { run: self.runs().len(), byte: 0 })
    }

    pub fn selected_text(&self, a: TextPos, b: TextPos) -> String {
        let mut out = String::new();
        let mut last: Option<&Run> = None;
        for (run, from, to) in self.covered(a, b) {
            if let Some(last) = last {
                out.push_str(joint(last, run));
            }
            out.push_str(&run.text[from..to]);
            last = Some(run);
        }
        out
    }

    /// Highlight boxes relative to the document origin.
    pub fn selection_rects(&self, a: TextPos, b: TextPos, mut width: impl FnMut(&str, &TextStyle) -> f32) -> Vec<Rect> {
        self.covered(a, b)
            .filter(|(_, from, to)| to > from)
            .map(|(run, from, to)| {
                let left = width(&run.text[..from], &run.style);
                let right = width(&run.text[..to], &run.style);
                Rect::new(run.rect.x + left, run.rect.y, right - left, run.rect.h)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::{Canvas, RecordingCanvas};
    use crate::theme::Theme;

    fn laid(src: &str, width: f32) -> Markdown {
        let mut md = Markdown::parse(src);
        md.layout(width, &Theme::dark(), &mut RecordingCanvas::new());
        md
    }

    fn measure(s: &str, style: &TextStyle) -> f32 {
        RecordingCanvas::new().measure_text(s, style).x
    }

    fn all(md: &Markdown) -> String {
        let first = md.pos_at(Point::new(-1.0, -1.0), measure).unwrap();
        let last = md.pos_at(Point::new(10_000.0, 10_000.0), measure).unwrap();
        md.selected_text(last, first)
    }

    #[test]
    fn a_wrapped_paragraph_copies_as_one_line() {
        let text = "one two three four five six seven eight nine ten";
        assert_eq!(all(&laid(text, 90.0)), text);
    }

    #[test]
    fn blocks_code_lines_and_cells_keep_their_breaks() {
        let md = laid("Title **bold**\n\n```\nlet a = 1;\n\nlet b = 2;\n```\n\n| x | y |\n|---|---|\n| 1 | 2 |", 500.0);
        assert_eq!(all(&md), "Title bold\nlet a = 1;\n\nlet b = 2;\nx\ty\n1\t2");
    }

    #[test]
    fn part_of_a_word_is_selected_by_its_place() {
        let md = laid("hello", 500.0);
        let run = md.runs()[0].clone();
        let at = |n: usize| {
            let x = run.rect.x + measure(&"hello"[..n], &run.style);
            md.pos_at(Point::new(x, run.rect.y + 2.0), measure).unwrap()
        };
        assert_eq!(md.selected_text(at(1), at(4)), "ell");
        let boxes = md.selection_rects(at(1), at(4), measure);
        assert_eq!(boxes.len(), 1);
        assert!(boxes[0].w > 0.0 && boxes[0].x > run.rect.x);
        assert!(md.selection_rects(at(2), at(2), measure).is_empty());
    }
}
