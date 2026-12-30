mod layout;
mod math;
mod paint;
pub mod parse;
mod select;
mod wrap;

use crate::canvas::Canvas;
use crate::geom::Point;
use crate::theme::Theme;
use crate::ui::Ui;

pub use layout::MarkdownHit;
pub use parse::{Block, Inline, InlineStyle, LinkRef, ListItem, TableAlign};
pub use select::TextPos;

use layout::LaidOut;
use parse::TopBlock;

#[derive(Clone, Debug, Default)]
pub struct Markdown {
    source: String,
    blocks: Vec<TopBlock>,
    cached: Option<LaidOut>,
    last_reparse_offset: usize,
    layout_passes: usize,
}

impl Markdown {
    pub fn parse(src: &str) -> Markdown {
        let blocks = parse::parse_from(src, 0);
        Markdown { source: src.to_string(), blocks, cached: None, last_reparse_offset: 0, layout_passes: 0 }
    }

    pub fn append(&mut self, more: &str) {
        if more.is_empty() {
            return;
        }
        self.source.push_str(more);
        self.cached = None;
        let mut reparse_from = 0;
        if let Some(mut last) = self.blocks.pop() {
            reparse_from = last.byte_start;
            while self
                .blocks
                .last()
                .is_some_and(|prev| should_reparse_prev(&self.source, prev, reparse_from, &last.block))
            {
                if let Some(prev) = self.blocks.pop() {
                    reparse_from = prev.byte_start;
                    last = prev;
                }
            }
        }
        // A formula closed just now may have been read as several blocks while it was open.
        let spans = echo_core::math::scan(&self.source);
        while spans.iter().any(|s| s.start < reparse_from && reparse_from < s.end) {
            let Some(prev) = self.blocks.pop() else { break };
            reparse_from = prev.byte_start;
        }
        self.last_reparse_offset = reparse_from;
        let tail = parse::parse_from(&self.source, reparse_from);
        self.blocks.extend(tail);
    }

    pub fn layout(&mut self, width: f32, theme: &Theme, canvas: &mut dyn Canvas) -> f32 {
        let clamped = width.max(1.0);
        let width_bits = clamped.to_bits();
        let sig = layout::theme_signature(theme);
        if let Some(c) = &self.cached {
            if c.width_bits == width_bits && c.theme_sig == sig {
                return c.height;
            }
        }
        self.layout_passes += 1;
        let laid = layout::compute_layout(&self.blocks, clamped, theme, canvas);
        let h = laid.height;
        self.cached = Some(laid);
        h
    }

    pub fn paint(&self, origin: Point, canvas: &mut dyn Canvas) {
        if let Some(c) = &self.cached {
            paint::paint_cmds(&c.cmds, origin, canvas);
        }
    }

    pub fn paint_in_ui<A: Clone>(
        &self,
        ui: &mut Ui<'_, A>,
        origin: Point,
        mut on_action: impl FnMut(&MarkdownHit) -> Option<A>,
    ) {
        let Some(c) = &self.cached else { return };
        paint::paint_cmds(&c.cmds, origin, ui.canvas());
        paint::record_ui_hits(&c.hits, origin, ui, &mut on_action);
    }

    pub fn source(&self) -> &str {
        &self.source
    }

    pub fn blocks(&self) -> Vec<&Block> {
        self.blocks.iter().map(|b| &b.block).collect()
    }

    pub fn height(&self) -> f32 {
        self.cached.as_ref().map_or(0.0, |c| c.height)
    }

    pub fn hits(&self, origin: Point) -> Vec<MarkdownHit> {
        self.cached.as_ref().map_or_else(Vec::new, |c| c.hits.iter().map(|h| h.translated(origin)).collect())
    }

    pub fn hit_test(&self, origin: Point, point: Point) -> Option<MarkdownHit> {
        let c = self.cached.as_ref()?;
        c.hits.iter().rev().map(|h| h.translated(origin)).find(|h| h.rect().contains(point))
    }

    pub fn last_reparse_offset(&self) -> usize {
        self.last_reparse_offset
    }

    pub fn layout_passes(&self) -> usize {
        self.layout_passes
    }
}

fn has_blank_line_before(source: &str, pos: usize) -> bool {
    let Some(before) = source.get(..pos).and_then(|s| s.strip_suffix('\n')) else {
        return false;
    };
    let before = before.strip_suffix('\r').unwrap_or(before);
    let prev_start = before.rfind('\n').map_or(0, |i| i + 1);
    before[prev_start..].bytes().all(|b| matches!(b, b' ' | b'\t' | b'\r'))
}

fn should_reparse_prev(source: &str, prev: &TopBlock, next_start: usize, next_block: &Block) -> bool {
    match &prev.block {
        Block::Table { .. } => !has_blank_line_before(source, next_start),
        Block::List { start: Some(_), .. } => {
            matches!(next_block, Block::Paragraph(_))
                && source
                    .get(next_start..)
                    .is_some_and(|s| s.trim_start_matches(' ').as_bytes().first().is_some_and(u8::is_ascii_digit))
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::canvas::RecordingCanvas;
    use crate::geom::Rect;
    use crate::input::{Button, Input};
    use crate::interact::Event;
    use crate::theme::HighContrast;
    use crate::ui::Session;

    #[test]
    fn layout_caches_by_width_and_theme() {
        let mut md = Markdown::parse("Hello **world**");
        let mut c = RecordingCanvas::new();
        let dark = Theme::dark();
        let light = Theme::light();

        let h1 = md.layout(300.0, &dark, &mut c);
        let h2 = md.layout(300.0, &dark, &mut c);
        assert_eq!(h1, h2);
        assert_eq!(md.layout_passes(), 1);

        let _ = md.layout(200.0, &dark, &mut c);
        assert_eq!(md.layout_passes(), 2);

        let _ = md.layout(200.0, &light, &mut c);
        assert_eq!(md.layout_passes(), 3);
    }

    #[test]
    fn paint_before_layout_is_noop() {
        let md = Markdown::parse("# Title");
        let mut c = RecordingCanvas::new();
        md.paint(Point::new(10.0, 20.0), &mut c);
        assert!(c.ops.is_empty());
    }

    #[test]
    fn append_reparses_only_from_last_top_block_and_matches_full_parse() {
        let full = "First paragraph.\n\nSecond paragraph.\n\n- item 1\n- item 2\n\n```rust\nlet x = 1;\n```";
        let expected = Markdown::parse(full);

        let mut streamed = Markdown::parse("First paragraph.\n\nSecond paragraph.");
        assert_eq!(streamed.blocks().len(), 2);

        streamed.append("\n\n- item 1");
        assert!(streamed.last_reparse_offset() > 0);
        let second_start = streamed.blocks[1].byte_start;
        assert_eq!(streamed.last_reparse_offset(), second_start);

        let list_start = streamed.blocks[2].byte_start;
        streamed.append("\n- item 2");
        assert_eq!(streamed.last_reparse_offset(), list_start);

        streamed.append("\n\n```rust\nlet x = 1;");
        assert_eq!(streamed.last_reparse_offset(), list_start);

        let code_start = streamed.blocks[3].byte_start;
        streamed.append("\n```");
        assert_eq!(streamed.last_reparse_offset(), code_start);

        assert_eq!(streamed.blocks(), expected.blocks());
    }

    #[test]
    fn append_char_by_char_matches_full_parse() {
        let full = "# Heading\n\n> Quote with [link](https://a.test)\n\n| A | B |\n| - | - |\n| 1 | 2 |\n\n- [x] Task";
        let expected = Markdown::parse(full);
        let mut streamed = Markdown::parse("");
        for ch in full.chars() {
            let mut buf = [0u8; 4];
            streamed.append(ch.encode_utf8(&mut buf));
        }
        assert_eq!(streamed.blocks(), expected.blocks());
    }

    #[test]
    fn append_char_by_char_handles_multiline_tables_and_ordered_lists() {
        let full = "| A | B |\n| - | - |\n| 1 | 2 |\n3 | 4\n\n1. first\n\n2. second";
        let expected = Markdown::parse(full);
        let mut streamed = Markdown::parse("");
        for ch in full.chars() {
            let mut buf = [0u8; 4];
            streamed.append(ch.encode_utf8(&mut buf));
        }
        assert_eq!(streamed.blocks(), expected.blocks());
    }

    #[test]
    fn streamed_display_math_matches_full_parse() {
        let full = "Text.\n\n\\[\na\n- b\n= c\n\\]\n\n$$\nx\n+ y\n$$\n\n> \\(z\\)";
        let expected = Markdown::parse(full);
        let mut streamed = Markdown::parse("");
        for ch in full.chars() {
            streamed.append(ch.encode_utf8(&mut [0u8; 4]));
        }
        assert_eq!(streamed.blocks(), expected.blocks());
        assert_eq!(expected.blocks().len(), 4);
    }

    #[test]
    fn math_is_drawn_in_the_math_font_and_unsupported_math_as_code() {
        use crate::canvas::DrawOp;
        let mut md = Markdown::parse("Area $\\pi r^2$, but $\\weird{x}$ stays.\n\n$$\\frac{a}{b}$$");
        let mut c = RecordingCanvas::new();
        md.layout(400.0, &Theme::dark(), &mut c);
        c.ops.clear();
        md.paint(Point::new(0.0, 0.0), &mut c);
        assert!(c.ops.iter().any(|o| matches!(o, DrawOp::Math { text, .. } if text == "𝜋")));
        assert!(c
            .ops
            .iter()
            .any(|o| matches!(o, DrawOp::Text { text, style, .. } if text.contains("\\weird{x}") && style.mono)));
        assert!(!c.ops.iter().any(|o| matches!(o, DrawOp::Text { text, .. } if text.contains('$'))));
    }

    #[test]
    fn wide_math_shrinks_then_falls_back_without_leaving_the_width() {
        use crate::canvas::DrawOp;
        let long = format!("$${}$$", vec!["a"; 60].join("+"));
        for (width, expect_math) in [(1200.0, true), (120.0, false)] {
            let mut md = Markdown::parse(&long);
            let mut c = RecordingCanvas::new();
            md.layout(width, &Theme::dark(), &mut c);
            c.ops.clear();
            md.paint(Point::new(0.0, 0.0), &mut c);
            assert_eq!(c.ops.iter().any(|o| matches!(o, DrawOp::Math { .. })), expect_math);
            for op in &c.ops {
                if let DrawOp::Text { rect, .. } = op {
                    assert!(rect.right() <= width + 0.5);
                }
            }
        }
    }

    #[test]
    fn a_line_with_tall_math_is_taller_and_does_not_overlap() {
        let height = |src: &str| {
            let mut md = Markdown::parse(src);
            md.layout(400.0, &Theme::dark(), &mut RecordingCanvas::new())
        };
        assert!(height("a $\\frac{1}{\\frac{2}{3}}$ b") > height("a b") + 6.0);
        assert_eq!(height("a b"), height("a c"));
    }

    #[test]
    fn hit_zones_cover_links_and_copy_buttons() {
        let md_src = "Visit [Echo](https://echo.local) now.\n\n```py\nprint('hi')\n```";
        let mut md = Markdown::parse(md_src);
        let mut c = RecordingCanvas::new();
        md.layout(400.0, &Theme::dark(), &mut c);
        let origin = Point::new(16.0, 24.0);
        let hits = md.hits(origin);
        assert_eq!(hits.len(), 2);

        let link_center = hits[0].rect().center();
        let copy_center = hits[1].rect().center();
        assert!(matches!(
            md.hit_test(origin, link_center),
            Some(MarkdownHit::Link { url, .. }) if url == "https://echo.local"
        ));
        assert!(matches!(
            md.hit_test(origin, copy_center),
            Some(MarkdownHit::CopyCode { code, lang, .. }) if code == "print('hi')" && lang == "py"
        ));

        #[derive(Clone, Debug, PartialEq)]
        enum Act {
            Open(String),
            Copy(String),
        }
        let mut s = Session::new();
        let bounds = Rect::new(0.0, 0.0, 440.0, 300.0);
        let draw = |s: &mut Session<Act>, input: Input| {
            let mut rc = RecordingCanvas::new();
            s.run(&mut rc, &Theme::dark(), 1.0, &input, bounds, |ui| {
                md.paint_in_ui(ui, origin, |hit| match hit {
                    MarkdownHit::Link { url, .. } => Some(Act::Open(url.clone())),
                    MarkdownHit::CopyCode { code, .. } => Some(Act::Copy(code.clone())),
                    MarkdownHit::Image { .. } => None,
                });
            })
        };
        draw(&mut s, Input::default());
        draw(&mut s, Input::at(link_center).press(Button::Left));
        let ev = draw(&mut s, Input::at(link_center).release(Button::Left));
        assert!(ev
            .iter()
            .any(|e| matches!(e, Event::Click { action: Some(Act::Open(u)), .. } if u == "https://echo.local")));

        draw(&mut s, Input::at(copy_center).press(Button::Left));
        let ev = draw(&mut s, Input::at(copy_center).release(Button::Left));
        assert!(ev
            .iter()
            .any(|e| matches!(e, Event::Click { action: Some(Act::Copy(code)), .. } if code == "print('hi')")));
    }

    #[test]
    fn all_themes_layout_and_paint_cleanly() {
        let mut md = Markdown::parse(
            "# Title\n\nParagraph with `code`, ~~strike~~, [link](https://x) and ![img](a.png)\n\n- [x] Done",
        );
        for theme in [Theme::dark(), Theme::light(), Theme::midnight(), Theme::high_contrast(HighContrast::black())] {
            let mut c = RecordingCanvas::new();
            let h = md.layout(280.0, &theme, &mut c);
            assert!(h > 0.0);
            md.paint(Point::new(0.0, 0.0), &mut c);
            assert!(!c.ops.is_empty());
        }
    }
}
