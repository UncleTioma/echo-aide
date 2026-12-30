use echo_core::math::Span;
use pulldown_cmark::{Alignment, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TableAlign {
    Left,
    Center,
    Right,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct LinkRef {
    pub url: String,
    pub id: usize,
}

#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct InlineStyle {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: Option<LinkRef>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Inline {
    Text { text: String, style: InlineStyle },
    HardBreak,
    Image { alt: String, url: String },
    /// A formula; `tex` has no delimiters.
    Math { tex: String, display: bool },
}

#[derive(Clone, PartialEq, Debug)]
pub struct ListItem {
    pub checked: Option<bool>,
    pub blocks: Vec<Block>,
}

#[derive(Clone, PartialEq, Debug)]
pub enum Block {
    Paragraph(Vec<Inline>),
    Heading { level: u8, inlines: Vec<Inline> },
    List { start: Option<u64>, items: Vec<ListItem> },
    BlockQuote(Vec<Block>),
    CodeBlock { lang: Option<String>, code: String },
    Table { alignments: Vec<TableAlign>, header: Vec<Vec<Inline>>, rows: Vec<Vec<Vec<Inline>>> },
    Rule,
}

#[derive(Clone, PartialEq, Debug)]
pub(crate) struct TopBlock {
    pub byte_start: usize,
    pub block: Block,
}

enum Frame {
    Heading { level: u8, inlines: Vec<Inline> },
    Paragraph { inlines: Vec<Inline> },
    BlockQuote { blocks: Vec<Block> },
    CodeBlock { lang: Option<String>, code: String },
    List { start: Option<u64>, items: Vec<ListItem> },
    Item { checked: Option<bool>, blocks: Vec<Block>, pending: Vec<Inline> },
    Table {
        alignments: Vec<TableAlign>,
        header: Vec<Vec<Inline>>,
        rows: Vec<Vec<Vec<Inline>>>,
    },
    TableHead { cells: Vec<Vec<Inline>> },
    TableRow { cells: Vec<Vec<Inline>> },
    TableCell { inlines: Vec<Inline> },
    Image { url: String, alt: String },
}

struct BuildState {
    frames: Vec<Frame>,
    top_blocks: Vec<TopBlock>,
    top_start: Option<usize>,
    bold: usize,
    italic: usize,
    strike: usize,
    links: Vec<LinkRef>,
    next_link_id: usize,
}

impl BuildState {
    fn new() -> Self {
        Self {
            frames: Vec::new(),
            top_blocks: Vec::new(),
            top_start: None,
            bold: 0,
            italic: 0,
            strike: 0,
            links: Vec::new(),
            next_link_id: 0,
        }
    }

    fn style(&self, code: bool) -> InlineStyle {
        InlineStyle {
            bold: self.bold > 0,
            italic: self.italic > 0,
            strike: self.strike > 0,
            code,
            link: self.links.last().cloned(),
        }
    }

    fn flush_item_pending(&mut self) {
        if let Some(Frame::Item { blocks, pending, .. }) = self.frames.last_mut() {
            if !pending.is_empty() {
                blocks.push(Block::Paragraph(std::mem::take(pending)));
            }
        }
    }

    fn push_frame(&mut self, frame: Frame, byte_start: usize) {
        if self.frames.is_empty() {
            self.top_start = Some(byte_start);
            self.next_link_id = 0;
        }
        self.frames.push(frame);
    }

    fn push_block(&mut self, block: Block, fallback_start: usize) {
        match self.frames.last_mut() {
            Some(Frame::BlockQuote { blocks }) => blocks.push(block),
            Some(Frame::Item { blocks, .. }) => blocks.push(block),
            None => {
                let byte_start = self.top_start.take().unwrap_or(fallback_start);
                self.top_blocks.push(TopBlock { byte_start, block });
            }
            _ => {}
        }
    }

    fn push_inline(&mut self, inline: Inline, fallback_start: usize) {
        let target = match self.frames.last_mut() {
            Some(Frame::Paragraph { inlines })
            | Some(Frame::Heading { inlines, .. })
            | Some(Frame::TableCell { inlines })
            | Some(Frame::Item { pending: inlines, .. }) => inlines,
            None => {
                self.top_blocks.push(TopBlock {
                    byte_start: fallback_start,
                    block: Block::Paragraph(vec![inline]),
                });
                return;
            }
            _ => return,
        };
        if let (Some(Inline::Text { text: prev, style: ps }), Inline::Text { text, style }) =
            (target.last_mut(), &inline)
        {
            if ps == style {
                prev.push_str(text);
                return;
            }
        }
        target.push(inline);
    }

    fn start_tag(&mut self, tag: Tag<'_>, byte_start: usize) {
        match tag {
            Tag::Paragraph => {
                self.flush_item_pending();
                self.push_frame(Frame::Paragraph { inlines: Vec::new() }, byte_start);
            }
            Tag::Heading { level, .. } => {
                self.flush_item_pending();
                let lvl = match level {
                    HeadingLevel::H1 => 1,
                    HeadingLevel::H2 => 2,
                    HeadingLevel::H3 => 3,
                    HeadingLevel::H4 | HeadingLevel::H5 | HeadingLevel::H6 => 4,
                };
                self.push_frame(Frame::Heading { level: lvl, inlines: Vec::new() }, byte_start);
            }
            Tag::BlockQuote(_) => {
                self.flush_item_pending();
                self.push_frame(Frame::BlockQuote { blocks: Vec::new() }, byte_start);
            }
            Tag::CodeBlock(kind) => {
                self.flush_item_pending();
                let lang = match kind {
                    CodeBlockKind::Indented => None,
                    CodeBlockKind::Fenced(info) => {
                        info.split_whitespace().next().filter(|s| !s.is_empty()).map(str::to_string)
                    }
                };
                self.push_frame(Frame::CodeBlock { lang, code: String::new() }, byte_start);
            }
            Tag::List(start) => {
                self.flush_item_pending();
                self.push_frame(Frame::List { start, items: Vec::new() }, byte_start);
            }
            Tag::Item => {
                self.push_frame(
                    Frame::Item { checked: None, blocks: Vec::new(), pending: Vec::new() },
                    byte_start,
                );
            }
            Tag::Table(aligns) => {
                self.flush_item_pending();
                let alignments = aligns
                    .into_iter()
                    .map(|a| match a {
                        Alignment::Center => TableAlign::Center,
                        Alignment::Right => TableAlign::Right,
                        Alignment::Left | Alignment::None => TableAlign::Left,
                    })
                    .collect();
                self.push_frame(
                    Frame::Table { alignments, header: Vec::new(), rows: Vec::new() },
                    byte_start,
                );
            }
            Tag::TableHead => {
                self.frames.push(Frame::TableHead { cells: Vec::new() });
            }
            Tag::TableRow => {
                self.frames.push(Frame::TableRow { cells: Vec::new() });
            }
            Tag::TableCell => {
                self.frames.push(Frame::TableCell { inlines: Vec::new() });
            }
            Tag::Strong => self.bold += 1,
            Tag::Emphasis => self.italic += 1,
            Tag::Strikethrough => self.strike += 1,
            Tag::Link { dest_url, .. } => {
                let id = self.next_link_id;
                self.next_link_id += 1;
                self.links.push(LinkRef { url: dest_url.into_string(), id });
            }
            Tag::Image { dest_url, .. } => {
                self.frames.push(Frame::Image { url: dest_url.into_string(), alt: String::new() });
            }
            _ => {}
        }
    }

    fn end_tag(&mut self, tag: TagEnd, fallback_start: usize) {
        match tag {
            TagEnd::Paragraph => {
                if matches!(self.frames.last(), Some(Frame::Paragraph { .. })) {
                    if let Some(Frame::Paragraph { inlines }) = self.frames.pop() {
                        self.push_block(Block::Paragraph(inlines), fallback_start);
                    }
                }
            }
            TagEnd::Heading(_) => {
                if matches!(self.frames.last(), Some(Frame::Heading { .. })) {
                    if let Some(Frame::Heading { level, inlines }) = self.frames.pop() {
                        self.push_block(Block::Heading { level, inlines }, fallback_start);
                    }
                }
            }
            TagEnd::BlockQuote(_) => {
                if matches!(self.frames.last(), Some(Frame::BlockQuote { .. })) {
                    if let Some(Frame::BlockQuote { blocks }) = self.frames.pop() {
                        self.push_block(Block::BlockQuote(blocks), fallback_start);
                    }
                }
            }
            TagEnd::CodeBlock => {
                if matches!(self.frames.last(), Some(Frame::CodeBlock { .. })) {
                    if let Some(Frame::CodeBlock { lang, mut code }) = self.frames.pop() {
                        if code.ends_with('\n') {
                            code.pop();
                            if code.ends_with('\r') {
                                code.pop();
                            }
                        }
                        self.push_block(Block::CodeBlock { lang, code }, fallback_start);
                    }
                }
            }
            TagEnd::List(_) => {
                if matches!(self.frames.last(), Some(Frame::List { .. })) {
                    if let Some(Frame::List { start, items }) = self.frames.pop() {
                        self.push_block(Block::List { start, items }, fallback_start);
                    }
                }
            }
            TagEnd::Item => {
                if matches!(self.frames.last(), Some(Frame::Item { .. })) {
                    if let Some(Frame::Item { checked, mut blocks, pending }) = self.frames.pop() {
                        if !pending.is_empty() {
                            blocks.push(Block::Paragraph(pending));
                        }
                        if let Some(Frame::List { items, .. }) = self.frames.last_mut() {
                            items.push(ListItem { checked, blocks });
                        }
                    }
                }
            }
            TagEnd::TableHead => {
                if matches!(self.frames.last(), Some(Frame::TableHead { .. })) {
                    if let Some(Frame::TableHead { cells }) = self.frames.pop() {
                        if let Some(Frame::Table { header, .. }) = self.frames.last_mut() {
                            if header.is_empty() {
                                *header = cells;
                            }
                        }
                    }
                }
            }
            TagEnd::TableRow => {
                if matches!(self.frames.last(), Some(Frame::TableRow { .. })) {
                    if let Some(Frame::TableRow { cells }) = self.frames.pop() {
                        match self.frames.last_mut() {
                            Some(Frame::TableHead { cells: head_cells }) => *head_cells = cells,
                            Some(Frame::Table { rows, .. }) => rows.push(cells),
                            _ => {}
                        }
                    }
                }
            }
            TagEnd::TableCell => {
                if matches!(self.frames.last(), Some(Frame::TableCell { .. })) {
                    if let Some(Frame::TableCell { inlines }) = self.frames.pop() {
                        match self.frames.last_mut() {
                            Some(Frame::TableHead { cells }) | Some(Frame::TableRow { cells }) => {
                                cells.push(inlines);
                            }
                            _ => {}
                        }
                    }
                }
            }
            TagEnd::Table => {
                if matches!(self.frames.last(), Some(Frame::Table { .. })) {
                    if let Some(Frame::Table { alignments, header, rows }) = self.frames.pop() {
                        self.push_block(Block::Table { alignments, header, rows }, fallback_start);
                    }
                }
            }
            TagEnd::Strong => self.bold = self.bold.saturating_sub(1),
            TagEnd::Emphasis => self.italic = self.italic.saturating_sub(1),
            TagEnd::Strikethrough => self.strike = self.strike.saturating_sub(1),
            TagEnd::Link => {
                self.links.pop();
            }
            TagEnd::Image => {
                if matches!(self.frames.last(), Some(Frame::Image { .. })) {
                    if let Some(Frame::Image { url, alt }) = self.frames.pop() {
                        self.push_inline(Inline::Image { alt, url }, fallback_start);
                    }
                }
            }
            _ => {}
        }
    }
}

fn parser_options() -> Options {
    let mut opts = Options::empty();
    opts.insert(Options::ENABLE_TABLES);
    opts.insert(Options::ENABLE_STRIKETHROUGH);
    opts.insert(Options::ENABLE_TASKLISTS);
    opts
}

/// Stands in for formula bytes while markdown is parsed, so offsets stay the same.
const MATH_FILL: char = '\u{1}';

fn mask_math(source: &str, spans: &[Span]) -> String {
    let mut out = String::with_capacity(source.len());
    let mut done = 0;
    for s in spans {
        out.push_str(&source[done..s.start]);
        out.extend(std::iter::repeat_n(MATH_FILL, s.end - s.start));
        done = s.end;
    }
    out.push_str(&source[done..]);
    out
}

/// Text of a paragraph-like frame: formulas come back as their own inlines.
fn push_text(state: &mut BuildState, text: &str, range: std::ops::Range<usize>, spans: &[Span], fallback: usize) {
    let mut at = range.start;
    // `text` differs from the source only for entities, which never touch a formula.
    let exact = text.len() == range.len();
    if exact && text.contains(MATH_FILL) {
        for s in spans.iter().filter(|s| s.start < range.end && s.end > range.start) {
            if s.start > at {
                let style = state.style(false);
                let plain = text[at - range.start..s.start - range.start].to_string();
                state.push_inline(Inline::Text { text: plain, style }, fallback);
            }
            if s.start >= range.start {
                state.push_inline(Inline::Math { tex: s.tex.clone(), display: s.display }, fallback);
            }
            at = s.end.min(range.end);
        }
        if at < range.end {
            let style = state.style(false);
            let plain = text[at - range.start..].to_string();
            state.push_inline(Inline::Text { text: plain, style }, fallback);
        }
    } else {
        let style = state.style(false);
        state.push_inline(Inline::Text { text: text.replace(MATH_FILL, ""), style }, fallback);
    }
}

fn line_start(source: &str, byte_idx: usize) -> usize {
    let mut idx = byte_idx.min(source.len());
    while idx > 0 && !source.is_char_boundary(idx) {
        idx -= 1;
    }
    source[..idx].rfind('\n').map_or(0, |pos| pos + 1)
}

fn is_br_tag(html: &str) -> bool {
    let trimmed = html.trim();
    trimmed.eq_ignore_ascii_case("<br>")
        || trimmed.eq_ignore_ascii_case("<br/>")
        || trimmed.eq_ignore_ascii_case("<br />")
}

pub(crate) fn parse_from(source: &str, start: usize) -> Vec<TopBlock> {
    let slice = source.get(start..).unwrap_or("");
    let mut state = BuildState::new();
    let spans = echo_core::math::scan(slice);
    let masked = mask_math(slice, &spans);
    let parser = Parser::new_ext(&masked, parser_options());
    for (event, range) in parser.into_offset_iter() {
        let abs_start = line_start(source, start + range.start);
        match event {
            Event::Start(tag) => state.start_tag(tag, abs_start),
            Event::End(tag_end) => state.end_tag(tag_end, abs_start),
            Event::Text(text) => match state.frames.last_mut() {
                // Code the scanner did not recognise (indented blocks) gets its source back.
                Some(Frame::CodeBlock { code, .. }) if text.contains(MATH_FILL) && text.len() == range.len() => {
                    code.push_str(&slice[range])
                }
                Some(Frame::CodeBlock { code, .. }) => code.push_str(&text),
                Some(Frame::Image { alt, .. }) if text.len() == range.len() => alt.push_str(&slice[range]),
                Some(Frame::Image { alt, .. }) => alt.push_str(&text),
                _ => push_text(&mut state, &text, range, &spans, abs_start),
            },
            // Math is found by our own scanner; pulldown's extension stays off.
            Event::InlineMath(_) | Event::DisplayMath(_) => {}
            Event::Code(text) => {
                if let Some(Frame::Image { alt, .. }) = state.frames.last_mut() {
                    alt.push_str(&text);
                } else {
                    let style = state.style(true);
                    state.push_inline(Inline::Text { text: text.into_string(), style }, abs_start);
                }
            }
            Event::SoftBreak => match state.frames.last_mut() {
                Some(Frame::CodeBlock { code, .. }) => code.push('\n'),
                Some(Frame::Image { alt, .. }) => alt.push(' '),
                _ => {
                    let style = state.style(false);
                    state.push_inline(Inline::Text { text: " ".to_string(), style }, abs_start);
                }
            },
            Event::HardBreak => {
                if let Some(Frame::CodeBlock { code, .. }) = state.frames.last_mut() {
                    code.push('\n');
                } else {
                    state.push_inline(Inline::HardBreak, abs_start);
                }
            }
            Event::InlineHtml(html) | Event::Html(html) => {
                if is_br_tag(&html) {
                    state.push_inline(Inline::HardBreak, abs_start);
                }
            }
            Event::Rule => {
                state.flush_item_pending();
                state.push_block(Block::Rule, abs_start);
            }
            Event::TaskListMarker(checked) => {
                for frame in state.frames.iter_mut().rev() {
                    if let Frame::Item { checked: slot, .. } = frame {
                        *slot = Some(checked);
                        break;
                    }
                }
            }
            Event::FootnoteReference(r) => {
                let style = state.style(false);
                state.push_inline(Inline::Text { text: format!("[{r}]"), style }, abs_start);
            }
        }
    }
    state.top_blocks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_headings_clamped_to_h4_and_inlines() {
        let md = "# H1\n\n##### H5\n\n**b** *i* ~~s~~ `c` [u](https://x.com) $x^2$ $$y$$";
        let blocks = parse_from(md, 0);
        assert_eq!(blocks.len(), 3);
        assert!(matches!(&blocks[0].block, Block::Heading { level: 1, .. }));
        assert!(matches!(&blocks[1].block, Block::Heading { level: 4, .. }));
        let Block::Paragraph(inlines) = &blocks[2].block else { panic!("expected paragraph") };
        assert!(inlines.iter().any(|i| matches!(i, Inline::Text { text, style } if text == "b" && style.bold)));
        assert!(inlines.iter().any(|i| matches!(i, Inline::Text { text, style } if text == "i" && style.italic)));
        assert!(inlines.iter().any(|i| matches!(i, Inline::Text { text, style } if text == "s" && style.strike)));
        assert!(inlines.iter().any(|i| matches!(i, Inline::Text { text, style } if text == "c" && style.code)));
        assert!(inlines
            .iter()
            .any(|i| matches!(i, Inline::Text { text, style } if text == "u" && style.link.as_ref().is_some_and(|l| l.url == "https://x.com"))));
        assert!(inlines.contains(&Inline::Math { tex: "x^2".into(), display: false }));
        assert!(inlines.contains(&Inline::Math { tex: "y".into(), display: true }));
    }

    #[test]
    fn math_delimiters_survive_markdown_rules() {
        let md = "a \\(x_1 * y_2\\) b\n\n$$\na\n= b\n$$\n\n| $|x|$ |\n| - |\n\n    $x$ indented";
        let blocks = parse_from(md, 0);
        assert_eq!(blocks.len(), 4);
        let Block::Paragraph(inlines) = &blocks[0].block else { panic!("paragraph") };
        assert_eq!(inlines[1], Inline::Math { tex: "x_1 * y_2".into(), display: false });
        assert_eq!(blocks[1].block, Block::Paragraph(vec![Inline::Math { tex: "a\n= b".into(), display: true }]));
        let Block::Table { header, .. } = &blocks[2].block else { panic!("table") };
        assert_eq!(header[0], [Inline::Math { tex: "|x|".into(), display: false }]);
        assert!(matches!(&blocks[3].block, Block::CodeBlock { code, .. } if code == "$x$ indented"));
    }

    #[test]
    fn parses_nested_and_task_lists() {
        let md = "- [x] Done\n  1. One\n  2. Two\n- [ ] Todo\n\n3. Start at three";
        let blocks = parse_from(md, 0);
        assert_eq!(blocks.len(), 2);
        let Block::List { start: None, items } = &blocks[0].block else { panic!("expected bullet list") };
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].checked, Some(true));
        assert_eq!(items[0].blocks.len(), 2);
        assert!(matches!(&items[0].blocks[1], Block::List { start: Some(1), .. }));
        assert_eq!(items[1].checked, Some(false));
        assert!(matches!(&blocks[1].block, Block::List { start: Some(3), .. }));
    }

    #[test]
    fn parses_table_blockquote_code_rule_and_image() {
        let md = "> quote\n\n```rust\nfn main() {}\n```\n\n    indented\n\n| A | B |\n| :--- | ---: |\n| 1 | 2 |\n\n---\n\n![logo](a.png)";
        let blocks = parse_from(md, 0);
        assert_eq!(blocks.len(), 6);
        assert!(matches!(&blocks[0].block, Block::BlockQuote(_)));
        assert!(matches!(&blocks[1].block, Block::CodeBlock { lang: Some(l), code } if l == "rust" && code == "fn main() {}"));
        assert!(matches!(&blocks[2].block, Block::CodeBlock { lang: None, code } if code == "indented"));
        let Block::Table { alignments, header, rows } = &blocks[3].block else { panic!("expected table") };
        assert_eq!(alignments, &[TableAlign::Left, TableAlign::Right]);
        assert_eq!(header.len(), 2);
        assert_eq!(rows.len(), 1);
        assert_eq!(blocks[4].block, Block::Rule);
        let Block::Paragraph(inlines) = &blocks[5].block else { panic!("expected image paragraph") };
        assert_eq!(inlines, &[Inline::Image { alt: "logo".into(), url: "a.png".into() }]);
    }

    #[test]
    fn handles_empty_and_malformed_without_panics() {
        for s in ["", "   \n\n", "```unclosed", "[broken](", "| a |\n| - |", "~~~", "> > >"] {
            let _ = parse_from(s, 0);
        }
    }
}
