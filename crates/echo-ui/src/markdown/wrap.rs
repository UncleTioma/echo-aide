use crate::canvas::{Canvas, TextStyle};
use crate::markdown::math::{self, MathBox};
use crate::markdown::parse::{Inline, InlineStyle};
use echo_core::math::parse;
use unicode_segmentation::UnicodeSegmentation;

pub(crate) const CODE_PAD_X: f32 = 4.0;
pub(crate) const IMAGE_PAD_X: f32 = 8.0;
pub(crate) const IMAGE_ICON_W: f32 = 16.0;
pub(crate) const IMAGE_GAP: f32 = 4.0;
pub(crate) const LINE_GAP: f32 = 2.0;
/// Air above and below a formula within its line.
const MATH_PAD: f32 = 2.0;
/// A wide formula shrinks down to this before it is shown as code.
const MIN_MATH_SCALE: f32 = 0.7;

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum LinePart {
    Text { text: String, style: InlineStyle, text_style: TextStyle, x: f32, width: f32, pad_x: f32 },
    Image { alt: String, url: String, x: f32, width: f32, height: f32, text_style: TextStyle },
    Math { math: MathBox, x: f32 },
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WrappedLine {
    pub parts: Vec<LinePart>,
    pub width: f32,
    pub height: f32,
    /// Where text sits within the line: offset from the top and its own height.
    pub text_top: f32,
    pub text_height: f32,
    /// Baseline of formulas, from the top.
    pub baseline: f32,
    /// A display formula on its own line.
    pub center: bool,
}

#[derive(Clone, Debug)]
enum Atom {
    Space {
        style: InlineStyle,
        text_style: TextStyle,
        width: f32,
    },
    Run {
        text: String,
        style: InlineStyle,
        text_style: TextStyle,
        width: f32,
        pad_x: f32,
    },
    Image {
        alt: String,
        url: String,
        width: f32,
        height: f32,
        text_style: TextStyle,
    },
    Break,
    Math {
        math: MathBox,
        display: bool,
    },
    /// Ends the line if anything is on it.
    Flush,
}

impl Atom {
    fn width(&self) -> f32 {
        match self {
            Atom::Space { width, .. } | Atom::Run { width, .. } | Atom::Image { width, .. } => *width,
            Atom::Math { math, .. } => math.width,
            Atom::Break | Atom::Flush => 0.0,
        }
    }
}

pub(crate) fn space_width(canvas: &mut dyn Canvas, style: &TextStyle) -> f32 {
    let ab = canvas.measure_text("a b", style).x;
    let packed = canvas.measure_text("ab", style).x;
    let diff = ab - packed;
    if diff > 0.0 {
        diff
    } else {
        canvas.measure_text(" ", style).x.max(style.size * 0.25)
    }
}

pub(crate) fn line_height(canvas: &mut dyn Canvas, style: &TextStyle) -> f32 {
    canvas.measure_text("Ag", style).y + LINE_GAP
}

pub(crate) fn inline_text_style(base: &TextStyle, style: &InlineStyle) -> TextStyle {
    if style.code {
        TextStyle { size: (base.size - 1.0).max(11.0), weight: if style.bold { 600 } else { 400 }, mono: true }
    } else {
        TextStyle {
            size: base.size,
            weight: if style.bold { base.weight.max(600) } else { base.weight },
            mono: base.mono,
        }
    }
}

/// The formula as a box no wider than `max_width`, or `None` to show its source.
fn fit_math(tex: &str, display: bool, base: f32, max_width: f32, canvas: &mut dyn Canvas) -> Option<MathBox> {
    let node = parse(tex).ok()?;
    let size = base * if display { 1.25 } else { 1.12 };
    let full = math::layout(&node, size, display, canvas);
    if full.width <= max_width {
        return Some(full);
    }
    let scale = max_width / full.width;
    if scale < MIN_MATH_SCALE {
        return None;
    }
    let small = math::layout(&node, size * scale * 0.98, display, canvas);
    (small.width <= max_width).then_some(small)
}

fn tokenize(inlines: &[Inline], base: &TextStyle, max_width: f32, canvas: &mut dyn Canvas) -> Vec<Atom> {
    let mut atoms = Vec::new();
    for inline in inlines {
        match inline {
            Inline::Math { tex, display } => {
                if *display {
                    atoms.push(Atom::Flush);
                }
                match fit_math(tex, *display, base.size, max_width, canvas) {
                    Some(math) => atoms.push(Atom::Math { math, display: *display }),
                    None => {
                        let style = InlineStyle { code: true, ..InlineStyle::default() };
                        let source = [Inline::Text { text: tex.clone(), style }];
                        atoms.extend(tokenize(&source, base, max_width, canvas));
                    }
                }
                if *display {
                    atoms.push(Atom::Flush);
                }
            }
            Inline::HardBreak => atoms.push(Atom::Break),
            Inline::Image { alt, url } => {
                let text_style = TextStyle { size: (base.size - 1.0).max(11.0), weight: 400, mono: false };
                let label = if alt.is_empty() { "[image]" } else { alt.as_str() };
                let m = canvas.measure_text(label, &text_style);
                let width = IMAGE_PAD_X * 2.0 + IMAGE_ICON_W + IMAGE_GAP + m.x;
                let height = (m.y + 6.0).max(24.0);
                atoms.push(Atom::Image { alt: alt.clone(), url: url.clone(), width, height, text_style });
            }
            Inline::Text { text, style } => {
                let ts = inline_text_style(base, style);
                let pad_x = if style.code { CODE_PAD_X } else { 0.0 };
                let mut sp_w: Option<f32> = None;
                let mut idx = 0;
                let bytes = text.as_bytes();
                while idx < bytes.len() {
                    let ch = text[idx..].chars().next().unwrap_or(' ');
                    if ch.is_whitespace() {
                        let start = idx;
                        while idx < bytes.len() {
                            let c = text[idx..].chars().next().unwrap_or('a');
                            if !c.is_whitespace() {
                                break;
                            }
                            idx += c.len_utf8();
                        }
                        if start < idx {
                            let w = *sp_w.get_or_insert_with(|| space_width(canvas, &ts));
                            atoms.push(Atom::Space { style: style.clone(), text_style: ts, width: w });
                        }
                    } else {
                        let start = idx;
                        while idx < bytes.len() {
                            let c = text[idx..].chars().next().unwrap_or(' ');
                            if c.is_whitespace() {
                                break;
                            }
                            idx += c.len_utf8();
                        }
                        let word = &text[start..idx];
                        let w = canvas.measure_text(word, &ts).x + 2.0 * pad_x;
                        atoms.push(Atom::Run {
                            text: word.to_string(),
                            style: style.clone(),
                            text_style: ts,
                            width: w,
                            pad_x,
                        });
                    }
                }
            }
        }
    }
    atoms
}

struct LineBuilder {
    parts: Vec<LinePart>,
    x: f32,
    height: f32,
    base_height: f32,
    pending_space: Option<(InlineStyle, TextStyle, f32)>,
    text_ascent: f32,
    /// Tallest ascent and descent of the formulas on the line.
    math: Option<(f32, f32)>,
    center: bool,
}

impl LineBuilder {
    fn new(base_height: f32, text_size: f32) -> Self {
        // Segoe UI: the baseline is about 1.08 em below the top of a centred line.
        let text_ascent = (LINE_GAP * 0.5 + text_size * 1.08).min(base_height);
        let parts = Vec::new();
        Self {
            parts,
            x: 0.0,
            height: base_height,
            base_height,
            pending_space: None,
            text_ascent,
            math: None,
            center: false,
        }
    }

    fn push_math(&mut self, math: MathBox, display: bool) {
        if let Some((_, _, sp_w)) = self.pending_space.take() {
            self.x += sp_w;
        }
        let (a, d) = self.math.unwrap_or((0.0, 0.0));
        self.math = Some((a.max(math.ascent + MATH_PAD), d.max(math.descent + MATH_PAD)));
        self.center = display;
        let width = math.width;
        self.parts.push(LinePart::Math { math, x: self.x });
        self.x += width;
    }

    fn flush_line(&mut self) -> WrappedLine {
        let text_height = self.height;
        let (height, text_top, baseline) = match self.math.take() {
            None => (text_height, 0.0, self.text_ascent),
            Some((a, d)) if self.center => (a + d, 0.0, a),
            Some((a, d)) => {
                let ascent = a.max(self.text_ascent);
                let descent = d.max(text_height - self.text_ascent);
                (ascent + descent, ascent - self.text_ascent, ascent)
            }
        };
        let out = WrappedLine {
            parts: std::mem::take(&mut self.parts),
            width: self.x,
            height,
            text_top,
            text_height,
            baseline,
            center: std::mem::take(&mut self.center),
        };
        self.x = 0.0;
        self.height = self.base_height;
        self.pending_space = None;
        out
    }

    fn push_run(
        &mut self,
        text: String,
        style: InlineStyle,
        text_style: TextStyle,
        width: f32,
        pad_x: f32,
        canvas: &mut dyn Canvas,
    ) {
        let lh = line_height(canvas, &text_style);
        self.height = self.height.max(lh);
        if let Some((sp_style, sp_ts, sp_w)) = self.pending_space.take() {
            if let Some(LinePart::Text { text: prev, style: ps, text_style: pts, x: px, width: pw, pad_x: ppx }) =
                self.parts.last_mut()
            {
                if *ps == style && *pts == text_style && *ps == sp_style {
                    prev.push(' ');
                    prev.push_str(&text);
                    *pw = canvas.measure_text(prev, pts).x + 2.0 * *ppx;
                    self.x = *px + *pw;
                    return;
                }
            }
            let _ = sp_ts;
            self.x += sp_w;
        }
        if let Some(LinePart::Text { text: prev, style: ps, text_style: pts, x: px, width: pw, pad_x: ppx }) =
            self.parts.last_mut()
        {
            if *ps == style && *pts == text_style {
                prev.push_str(&text);
                *pw = canvas.measure_text(prev, pts).x + 2.0 * *ppx;
                self.x = *px + *pw;
                return;
            }
        }
        self.parts.push(LinePart::Text { text, style, text_style, x: self.x, width, pad_x });
        self.x += width;
    }

    fn push_image(&mut self, alt: String, url: String, width: f32, height: f32, text_style: TextStyle) {
        if let Some((_, _, sp_w)) = self.pending_space.take() {
            self.x += sp_w;
        }
        self.height = self.height.max(height);
        self.parts.push(LinePart::Image { alt, url, x: self.x, width, height, text_style });
        self.x += width;
    }
}

struct RunSpec<'a> {
    style: &'a InlineStyle,
    text_style: TextStyle,
    pad_x: f32,
}

fn push_broken_run(
    line: &mut LineBuilder,
    lines: &mut Vec<WrappedLine>,
    text: &str,
    spec: &RunSpec<'_>,
    max_width: f32,
    canvas: &mut dyn Canvas,
) {
    let mut chunk = String::new();
    let mut chunk_w = 0.0;
    for g in text.graphemes(true) {
        let mut cand = String::with_capacity(chunk.len() + g.len());
        cand.push_str(&chunk);
        cand.push_str(g);
        let cand_w = canvas.measure_text(&cand, &spec.text_style).x + 2.0 * spec.pad_x;
        let sp_w = line.pending_space.as_ref().map_or(0.0, |s| s.2);
        if (!chunk.is_empty() || !line.parts.is_empty()) && line.x + sp_w + cand_w > max_width {
            if !chunk.is_empty() {
                line.push_run(chunk, spec.style.clone(), spec.text_style, chunk_w, spec.pad_x, canvas);
            }
            lines.push(line.flush_line());
            chunk = g.to_string();
            chunk_w = canvas.measure_text(&chunk, &spec.text_style).x + 2.0 * spec.pad_x;
        } else {
            chunk = cand;
            chunk_w = cand_w;
        }
    }
    if !chunk.is_empty() {
        line.push_run(chunk, spec.style.clone(), spec.text_style, chunk_w, spec.pad_x, canvas);
    }
}

fn push_atom_group(
    group: &[Atom],
    line: &mut LineBuilder,
    lines: &mut Vec<WrappedLine>,
    max_width: f32,
    canvas: &mut dyn Canvas,
) {
    for atom in group {
        match atom {
            Atom::Run { text, style, text_style, width, pad_x } => {
                let sp_w = line.pending_space.as_ref().map_or(0.0, |s| s.2);
                if line.x + sp_w + *width <= max_width {
                    line.push_run(text.clone(), style.clone(), *text_style, *width, *pad_x, canvas);
                } else {
                    if !line.parts.is_empty() {
                        lines.push(line.flush_line());
                    }
                    if *width <= max_width {
                        line.push_run(text.clone(), style.clone(), *text_style, *width, *pad_x, canvas);
                    } else {
                        let spec = RunSpec { style, text_style: *text_style, pad_x: *pad_x };
                        push_broken_run(line, lines, text, &spec, max_width, canvas);
                    }
                }
            }
            Atom::Image { alt, url, width, height, text_style } => {
                let sp_w = line.pending_space.as_ref().map_or(0.0, |s| s.2);
                if !line.parts.is_empty() && line.x + sp_w + *width > max_width {
                    lines.push(line.flush_line());
                }
                line.push_image(alt.clone(), url.clone(), *width, *height, *text_style);
            }
            Atom::Math { math, display } => {
                let sp_w = line.pending_space.as_ref().map_or(0.0, |s| s.2);
                if !line.parts.is_empty() && line.x + sp_w + math.width > max_width {
                    lines.push(line.flush_line());
                }
                line.push_math(math.clone(), *display);
            }
            Atom::Space { .. } | Atom::Break | Atom::Flush => {}
        }
    }
}

pub(crate) fn wrap_inlines(
    inlines: &[Inline],
    max_width: f32,
    base: &TextStyle,
    canvas: &mut dyn Canvas,
) -> Vec<WrappedLine> {
    let max_width = max_width.max(1.0);
    let base_h = line_height(canvas, base);
    let atoms = tokenize(inlines, base, max_width, canvas);
    let mut lines = Vec::new();
    let mut line = LineBuilder::new(base_h, base.size);
    let mut i = 0;

    while i < atoms.len() {
        match &atoms[i] {
            Atom::Break => {
                lines.push(line.flush_line());
                i += 1;
            }
            Atom::Flush => {
                if !line.parts.is_empty() {
                    lines.push(line.flush_line());
                }
                line.pending_space = None;
                i += 1;
            }
            Atom::Space { style, text_style, width } => {
                if !line.parts.is_empty() && line.pending_space.is_none() {
                    line.pending_space = Some((style.clone(), *text_style, *width));
                }
                i += 1;
            }
            Atom::Run { .. } | Atom::Image { .. } | Atom::Math { .. } => {
                let mut end = i + 1;
                while end < atoms.len() && !matches!(atoms[end], Atom::Space { .. } | Atom::Break | Atom::Flush) {
                    end += 1;
                }
                let group_w: f32 = atoms[i..end].iter().map(Atom::width).sum();
                let sp_w = line.pending_space.as_ref().map_or(0.0, |s| s.2);
                if !line.parts.is_empty() && line.x + sp_w + group_w > max_width {
                    lines.push(line.flush_line());
                }
                push_atom_group(&atoms[i..end], &mut line, &mut lines, max_width, canvas);
                i = end;
            }
        }
    }

    if !line.parts.is_empty() || lines.is_empty() {
        lines.push(line.flush_line());
    }
    lines
}

pub(crate) fn cell_widths(inlines: &[Inline], base: &TextStyle, canvas: &mut dyn Canvas) -> (f32, f32) {
    let atoms = tokenize(inlines, base, f32::INFINITY, canvas);
    let mut nat_max = 0.0f32;
    let mut cur_line = 0.0f32;
    let mut min_word = 0.0f32;
    let mut i = 0;
    while i < atoms.len() {
        match &atoms[i] {
            Atom::Break | Atom::Flush => {
                nat_max = nat_max.max(cur_line);
                cur_line = 0.0;
                i += 1;
            }
            Atom::Space { width, .. } => {
                if cur_line > 0.0 {
                    cur_line += *width;
                }
                i += 1;
            }
            Atom::Run { .. } | Atom::Image { .. } | Atom::Math { .. } => {
                let mut end = i + 1;
                while end < atoms.len() && !matches!(atoms[end], Atom::Space { .. } | Atom::Break | Atom::Flush) {
                    end += 1;
                }
                let gw: f32 = atoms[i..end].iter().map(Atom::width).sum();
                min_word = min_word.max(gw);
                cur_line += gw;
                i = end;
            }
        }
    }
    (nat_max.max(cur_line), min_word)
}

pub(crate) fn wrap_code_lines(code: &str, max_width: f32, style: &TextStyle, canvas: &mut dyn Canvas) -> Vec<String> {
    let max_width = max_width.max(1.0);
    let mut out = Vec::new();
    for raw in code.split('\n') {
        if raw.is_empty() {
            out.push(String::new());
            continue;
        }
        if canvas.measure_text(raw, style).x <= max_width {
            out.push(raw.to_string());
            continue;
        }
        let mut cur = String::new();
        let mut last_ws: Option<usize> = None;
        let mut seen_non_ws = false;
        for g in raw.graphemes(true) {
            let is_ws = g.chars().all(char::is_whitespace);
            if !is_ws {
                seen_non_ws = true;
            }
            let mut cand = String::with_capacity(cur.len() + g.len());
            cand.push_str(&cur);
            cand.push_str(g);
            if !cur.is_empty() && canvas.measure_text(&cand, style).x > max_width {
                if let Some(split_at) = last_ws {
                    let prefix = cur[..split_at].to_string();
                    let rest_start = cur[split_at..].chars().next().map_or(split_at, |c| split_at + c.len_utf8());
                    let rest = cur[rest_start..].to_string();
                    out.push(prefix);
                    cur = rest;
                    cur.push_str(g);
                    last_ws = None;
                    seen_non_ws = !cur.chars().all(char::is_whitespace);
                    continue;
                }
                out.push(std::mem::take(&mut cur));
                cur.push_str(g);
                last_ws = None;
                seen_non_ws = !is_ws;
            } else {
                if is_ws && seen_non_ws {
                    last_ws = Some(cur.len());
                }
                cur = cand;
            }
        }
        if !cur.is_empty() {
            out.push(cur);
        }
    }
    if out.is_empty() {
        out.push(String::new());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::RecordingCanvas;
    use crate::markdown::parse::{parse_from, Block};

    fn body() -> TextStyle {
        TextStyle::new(13.0, 400)
    }

    fn text_of(lines: &[WrappedLine]) -> Vec<String> {
        lines
            .iter()
            .map(|l| {
                l.parts
                    .iter()
                    .map(|p| match p {
                        LinePart::Text { text, .. } => text.as_str(),
                        LinePart::Image { alt, .. } => alt.as_str(),
                        LinePart::Math { .. } => "<math>",
                    })
                    .collect::<String>()
            })
            .collect()
    }

    #[test]
    fn wraps_cyrillic_and_breaks_long_word_by_chars() {
        let mut c = RecordingCanvas::new();
        let blocks = parse_from("Привіт найдовшеслово тут", 0);
        let Block::Paragraph(inlines) = &blocks[0].block else { panic!("para") };
        let lines = wrap_inlines(inlines, 55.0, &body(), &mut c);
        let got = text_of(&lines);
        assert_eq!(got, vec!["Привіт", "найдовше", "слово", "тут"]);
    }

    #[test]
    fn keeps_emoji_grapheme_clusters_unbreakable() {
        let mut c = RecordingCanvas::new();
        let family = "👨\u{200d}👩\u{200d}👧\u{200d}👦";
        let flag = "🇺🇦";
        let src = format!("Hi {family} {flag}");
        let blocks = parse_from(&src, 0);
        let Block::Paragraph(inlines) = &blocks[0].block else { panic!("para") };
        let lines = wrap_inlines(inlines, 30.0, &body(), &mut c);
        let got = text_of(&lines);
        assert_eq!(got, vec!["Hi", family, flag]);
    }

    #[test]
    fn glues_punctuation_to_styled_run() {
        let mut c = RecordingCanvas::new();
        let blocks = parse_from("Hello [link](https://example.com).", 0);
        let Block::Paragraph(inlines) = &blocks[0].block else { panic!("para") };
        let lines = wrap_inlines(inlines, 65.0, &body(), &mut c);
        assert_eq!(text_of(&lines), vec!["Hello", "link."]);
    }

    #[test]
    fn tiny_width_terminates_without_panic() {
        let mut c = RecordingCanvas::new();
        let blocks = parse_from("abc 🇺🇦 абв", 0);
        let Block::Paragraph(inlines) = &blocks[0].block else { panic!("para") };
        let lines = wrap_inlines(inlines, 0.0, &body(), &mut c);
        assert!(!lines.is_empty());
    }

    #[test]
    fn code_wrapping_preserves_leading_indent() {
        let mut c = RecordingCanvas::new();
        let style = TextStyle { size: 12.0, weight: 400, mono: true };
        let lines = wrap_code_lines("    alpha beta gamma", 60.0, &style, &mut c);
        assert!(lines[0].starts_with("    "));
        assert!(lines.len() >= 2);
    }
}
