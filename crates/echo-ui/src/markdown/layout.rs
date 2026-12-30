use crate::canvas::{Canvas, TextAlign, TextOpts, TextStyle};
use crate::geom::{Color, Point, Rect};
use crate::markdown::math::Painted;
use crate::markdown::parse::{Block, Inline, ListItem, TableAlign, TopBlock};
use crate::markdown::select::Run;
use crate::markdown::wrap::{
    cell_widths, line_height, wrap_code_lines, wrap_inlines, LinePart, WrappedLine, IMAGE_GAP, IMAGE_ICON_W,
    IMAGE_PAD_X,
};
use crate::theme::{Theme, ThemeKind};
use echo_core::i18n::{language, tr, Language};
use std::hash::{Hash, Hasher};

const BLOCK_GAP: f32 = 8.0;
const HEADING_EXTRA_TOP: f32 = 4.0;
const QUOTE_BAR_W: f32 = 3.0;
const QUOTE_INDENT: f32 = 12.0;
const QUOTE_PAD_Y: f32 = 2.0;
const CODE_HEADER_H: f32 = 28.0;
const CODE_PAD_X: f32 = 12.0;
const CODE_PAD_Y: f32 = 10.0;
const CELL_PAD_X: f32 = 10.0;
const CELL_PAD_Y: f32 = 6.0;
const RULE_PAD_Y: f32 = 4.0;
const CHECK_GLYPH: char = '\u{E73E}';
const COPY_GLYPH: char = '\u{E8C8}';
const IMAGE_GLYPH: char = '\u{E91B}';

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum DrawCmd {
    FillRRect { rect: Rect, radius: f32, color: Color },
    StrokeRRect { rect: Rect, radius: f32, width: f32, color: Color },
    Text { text: String, rect: Rect, style: TextStyle, color: Color, opts: TextOpts },
    Glyph { glyph: char, rect: Rect, size: f32, color: Color },
    Line { a: Point, b: Point, width: f32, color: Color },
    Math { text: String, origin: Point, size: f32, y_scale: f32, color: Color },
    PushClip { rect: Rect, radius: f32 },
    PopClip,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MarkdownHit {
    Link { rect: Rect, url: String, label: String },
    CopyCode { rect: Rect, code: String, lang: String },
    Image { rect: Rect, alt: String, url: String },
}

impl MarkdownHit {
    pub fn rect(&self) -> Rect {
        match self {
            MarkdownHit::Link { rect, .. } | MarkdownHit::CopyCode { rect, .. } | MarkdownHit::Image { rect, .. } => {
                *rect
            }
        }
    }

    pub fn translated(&self, origin: Point) -> MarkdownHit {
        match self {
            MarkdownHit::Link { rect, url, label } => {
                MarkdownHit::Link { rect: rect.translate(origin.x, origin.y), url: url.clone(), label: label.clone() }
            }
            MarkdownHit::CopyCode { rect, code, lang } => MarkdownHit::CopyCode {
                rect: rect.translate(origin.x, origin.y),
                code: code.clone(),
                lang: lang.clone(),
            },
            MarkdownHit::Image { rect, alt, url } => {
                MarkdownHit::Image { rect: rect.translate(origin.x, origin.y), alt: alt.clone(), url: url.clone() }
            }
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct LaidOut {
    pub width_bits: u32,
    pub theme_sig: u64,
    pub height: f32,
    pub cmds: Vec<DrawCmd>,
    pub hits: Vec<MarkdownHit>,
    pub runs: Vec<Run>,
}

#[derive(Clone, Copy)]
struct Palette {
    text: Color,
    text_strong: Color,
    muted: Color,
    code_bg: Color,
    code_fg: Color,
    code_block_bg: Color,
    code_header_bg: Color,
    code_text: Color,
    link: Color,
    border: Color,
    divider: Color,
    line: Color,
    quote_bar: Color,
    quote_bg: Color,
    table_head_bg: Color,
    checkbox_on: Color,
    checkbox_tick: Color,
    checkbox_off_bg: Color,
    checkbox_off_border: Color,
    copy_bg: Color,
    image_bg: Color,
    image_border: Color,
    radius_sm: f32,
    radius_md: f32,
    radius_lg: f32,
    body_style: TextStyle,
    caption_style: TextStyle,
    tiny_style: TextStyle,
    space_xs: f32,
    space_sm: f32,
}

impl Palette {
    fn from_theme(t: &Theme) -> Self {
        let surface_or_fill = |fill: Color| if fill.a > 0.0 { fill } else { t.surface };
        Self {
            text: t.text,
            text_strong: t.text_strong,
            muted: t.text_dim,
            code_bg: surface_or_fill(t.fill_hover),
            code_fg: t.icon,
            code_block_bg: t.card,
            code_header_bg: surface_or_fill(t.fill),
            code_text: t.text,
            link: t.info,
            border: if t.kind == ThemeKind::HighContrast { t.border } else { t.card_line },
            divider: t.divider,
            line: t.line,
            quote_bar: t.accent,
            quote_bg: t.fill,
            table_head_bg: surface_or_fill(t.fill),
            checkbox_on: t.accent,
            checkbox_tick: t.on_accent,
            checkbox_off_bg: t.input_bg,
            checkbox_off_border: t.text_faint,
            copy_bg: t.fill,
            image_bg: t.fill,
            image_border: t.border,
            radius_sm: t.radius_sm,
            radius_md: t.radius_md,
            radius_lg: t.radius_lg,
            body_style: t.font_body,
            caption_style: t.font_caption,
            tiny_style: t.font_tiny,
            space_xs: t.space_xs,
            space_sm: t.space_sm,
        }
    }
}

pub(crate) fn theme_signature(t: &Theme) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let kind_byte: u8 = match t.kind {
        ThemeKind::Dark => 0,
        ThemeKind::Light => 1,
        ThemeKind::Midnight => 2,
        ThemeKind::HighContrast => 3,
    };
    kind_byte.hash(&mut h);
    (language() == Language::Uk).hash(&mut h);
    for c in [
        t.text,
        t.text_strong,
        t.text_dim,
        t.text_faint,
        t.icon,
        t.info,
        t.accent,
        t.on_accent,
        t.card,
        t.card_line,
        t.surface,
        t.input_bg,
        t.fill,
        t.fill_hover,
        t.border,
        t.divider,
        t.line,
    ] {
        for v in [c.r, c.g, c.b, c.a] {
            v.to_bits().hash(&mut h);
        }
    }
    for s in [t.font_body, t.font_caption, t.font_tiny] {
        s.size.to_bits().hash(&mut h);
        s.weight.hash(&mut h);
        s.mono.hash(&mut h);
    }
    for v in [t.radius_sm, t.radius_md, t.radius_lg, t.space_xs, t.space_sm] {
        v.to_bits().hash(&mut h);
    }
    h.finish()
}

#[derive(Clone, Copy)]
struct LayoutBox {
    x: f32,
    y: f32,
    width: f32,
    depth: usize,
    color: Color,
}

impl LayoutBox {
    fn with_y(self, y: f32) -> Self {
        Self { y, ..self }
    }
}

struct LayoutCtx<'a> {
    palette: Palette,
    canvas: &'a mut dyn Canvas,
    cmds: Vec<DrawCmd>,
    hits: Vec<MarkdownHit>,
    runs: Vec<Run>,
    /// Counts paragraphs, cells and code lines.
    flow: u32,
}

impl<'a> LayoutCtx<'a> {
    fn new(theme: &Theme, canvas: &'a mut dyn Canvas) -> Self {
        let palette = Palette::from_theme(theme);
        Self { palette, canvas, cmds: Vec::new(), hits: Vec::new(), runs: Vec::new(), flow: 0 }
    }

    fn heading_style(&self, level: u8) -> TextStyle {
        match level {
            1 => TextStyle::new(20.0, 700),
            2 => TextStyle::new(17.0, 600),
            3 => TextStyle::new(15.0, 600),
            _ => TextStyle::new(14.0, 600),
        }
    }

    fn emit_lines(
        &mut self,
        lines: &[WrappedLine],
        x: f32,
        y: f32,
        box_w: f32,
        align: TableAlign,
        base_color: Color,
    ) -> f32 {
        let mut cy = y;
        self.flow += 1;
        for line in lines {
            let (ty, th) = (cy + line.text_top, line.text_height);
            let align = if line.center { TableAlign::Center } else { align };
            let dx = match align {
                TableAlign::Left => 0.0,
                TableAlign::Center => ((box_w - line.width) * 0.5).max(0.0),
                TableAlign::Right => (box_w - line.width).max(0.0),
            };
            let mut active_link: Option<(usize, Rect, String, String)> = None;
            for part in &line.parts {
                match part {
                    LinePart::Text { text, style, text_style, x: px, width, pad_x } => {
                        let rect = Rect::new(x + dx + *px, ty, *width, th);
                        let color = if style.link.is_some() {
                            self.palette.link
                        } else if style.code {
                            self.palette.code_fg
                        } else if style.italic && !style.bold {
                            self.palette.muted
                        } else if style.bold {
                            self.palette.text_strong
                        } else {
                            base_color
                        };
                        if style.code {
                            self.cmds.push(DrawCmd::FillRRect {
                                rect: Rect::new(rect.x, ty + 1.0, *width, (th - 2.0).max(1.0)),
                                radius: 4.0,
                                color: self.palette.code_bg,
                            });
                        }
                        let text_rect = Rect::new(rect.x + *pad_x, ty, (*width - 2.0 * *pad_x).max(0.0), th);
                        self.runs.push(Run {
                            rect: text_rect,
                            text: text.clone(),
                            style: *text_style,
                            flow: self.flow,
                            wrap: " ",
                        });
                        self.cmds.push(DrawCmd::Text {
                            text: text.clone(),
                            rect: text_rect,
                            style: *text_style,
                            color,
                            opts: TextOpts { align: TextAlign::Start, ellipsis: false },
                        });
                        if let Some(link) = &style.link {
                            let uy = ty + th - 2.0;
                            self.cmds.push(DrawCmd::Line {
                                a: Point::new(rect.x, uy),
                                b: Point::new(rect.right(), uy),
                                width: 1.0,
                                color: self.palette.link.mul_alpha(0.6),
                            });
                            if let Some((lid, ref mut lr, _, ref mut lbl)) = active_link {
                                if lid == link.id {
                                    lr.w = (rect.right() - lr.x).max(lr.w);
                                    lbl.push_str(text);
                                } else {
                                    let prev = active_link.take();
                                    if let Some((_, pr, pu, pl)) = prev {
                                        self.hits.push(MarkdownHit::Link { rect: pr, url: pu, label: pl });
                                    }
                                    active_link = Some((link.id, rect, link.url.clone(), text.clone()));
                                }
                            } else {
                                active_link = Some((link.id, rect, link.url.clone(), text.clone()));
                            }
                        } else if let Some((_, pr, pu, pl)) = active_link.take() {
                            self.hits.push(MarkdownHit::Link { rect: pr, url: pu, label: pl });
                        }
                        if style.strike {
                            let sy = ty + th * 0.52;
                            self.cmds.push(DrawCmd::Line {
                                a: Point::new(rect.x, sy),
                                b: Point::new(rect.right(), sy),
                                width: 1.0,
                                color,
                            });
                        }
                    }
                    LinePart::Math { math, x: px } => {
                        if let Some((_, pr, pu, pl)) = active_link.take() {
                            self.hits.push(MarkdownHit::Link { rect: pr, url: pu, label: pl });
                        }
                        let origin = Point::new(x + dx + *px, cy + line.baseline);
                        math.paint(origin, base_color, |p| {
                            self.cmds.push(match p {
                                Painted::Glyph { text, origin, size, y_scale, color } => {
                                    DrawCmd::Math { text, origin, size, y_scale, color }
                                }
                                Painted::Line { a, b, width, color } => DrawCmd::Line { a, b, width, color },
                            });
                        });
                    }
                    LinePart::Image { alt, url, x: px, width, height, text_style } => {
                        if let Some((_, pr, pu, pl)) = active_link.take() {
                            self.hits.push(MarkdownHit::Link { rect: pr, url: pu, label: pl });
                        }
                        let rect = Rect::new(x + dx + *px, cy + (line.height - *height) * 0.5, *width, *height);
                        self.cmds.push(DrawCmd::FillRRect {
                            rect,
                            radius: self.palette.radius_sm,
                            color: self.palette.image_bg,
                        });
                        self.cmds.push(DrawCmd::StrokeRRect {
                            rect,
                            radius: self.palette.radius_sm,
                            width: 1.0,
                            color: self.palette.image_border,
                        });
                        self.cmds.push(DrawCmd::Glyph {
                            glyph: IMAGE_GLYPH,
                            rect: Rect::new(rect.x + IMAGE_PAD_X, rect.y, IMAGE_ICON_W, rect.h),
                            size: 13.0,
                            color: self.palette.muted,
                        });
                        let label = if alt.is_empty() { "[image]".to_string() } else { alt.clone() };
                        let tx = rect.x + IMAGE_PAD_X + IMAGE_ICON_W + IMAGE_GAP;
                        self.cmds.push(DrawCmd::Text {
                            text: label,
                            rect: Rect::new(tx, rect.y, (rect.right() - IMAGE_PAD_X - tx).max(0.0), rect.h),
                            style: *text_style,
                            color: self.palette.muted,
                            opts: TextOpts { align: TextAlign::Start, ellipsis: false },
                        });
                        self.hits.push(MarkdownHit::Image { rect, alt: alt.clone(), url: url.clone() });
                    }
                }
            }
            if let Some((_, pr, pu, pl)) = active_link.take() {
                self.hits.push(MarkdownHit::Link { rect: pr, url: pu, label: pl });
            }
            cy += line.height;
        }
        cy - y
    }

    fn layout_blocks(&mut self, blocks: &[Block], area: LayoutBox) -> f32 {
        let mut cy = area.y;
        for (i, block) in blocks.iter().enumerate() {
            if i > 0 {
                cy += BLOCK_GAP;
                if matches!(block, Block::Heading { .. }) {
                    cy += HEADING_EXTRA_TOP;
                }
            }
            cy += self.layout_block(block, area.with_y(cy));
        }
        cy - area.y
    }

    fn layout_block(&mut self, block: &Block, area: LayoutBox) -> f32 {
        let LayoutBox { x, y, width, depth, color } = area;
        match block {
            Block::Paragraph(inlines) => {
                let style = self.palette.body_style;
                let lines = wrap_inlines(inlines, width, &style, self.canvas);
                self.emit_lines(&lines, x, y, width, TableAlign::Left, color)
            }
            Block::Heading { level, inlines } => {
                let style = self.heading_style(*level);
                let lines = wrap_inlines(inlines, width, &style, self.canvas);
                self.emit_lines(&lines, x, y, width, TableAlign::Left, self.palette.text_strong)
            }
            Block::Rule => {
                let rect = Rect::new(x, y + RULE_PAD_Y, width.max(1.0), 1.0);
                self.cmds.push(DrawCmd::FillRRect { rect, radius: 0.5, color: self.palette.divider });
                RULE_PAD_Y * 2.0 + 1.0
            }
            Block::BlockQuote(inner) => {
                let inner_x = x + QUOTE_INDENT;
                let inner_w = (width - QUOTE_INDENT).max(1.0);
                let bg_idx = self.cmds.len();
                let mut inner_h = 0.0;
                if self.palette.quote_bg.a > 0.0 {
                    self.cmds.push(DrawCmd::FillRRect {
                        rect: Rect::default(),
                        radius: self.palette.radius_sm,
                        color: self.palette.quote_bg,
                    });
                }
                let bar_idx = self.cmds.len();
                self.cmds.push(DrawCmd::FillRRect {
                    rect: Rect::default(),
                    radius: QUOTE_BAR_W * 0.5,
                    color: self.palette.quote_bar,
                });
                let muted = self.palette.muted;
                let quote_area = LayoutBox { x: inner_x, y: y + QUOTE_PAD_Y, width: inner_w, depth, color: muted };
                inner_h += self.layout_blocks(inner, quote_area);
                let total_h = inner_h + QUOTE_PAD_Y * 2.0;
                if self.palette.quote_bg.a > 0.0 {
                    if let Some(DrawCmd::FillRRect { rect, .. }) = self.cmds.get_mut(bg_idx) {
                        *rect = Rect::new(x, y, width.max(QUOTE_INDENT), total_h);
                    }
                }
                if let Some(DrawCmd::FillRRect { rect, .. }) = self.cmds.get_mut(bar_idx) {
                    *rect = Rect::new(x, y, QUOTE_BAR_W, total_h);
                }
                total_h
            }
            Block::List { start, items } => self.layout_list(area, *start, items),
            Block::CodeBlock { lang, code } => self.layout_code_block(x, y, width, lang.as_deref(), code),
            Block::Table { alignments, header, rows } => self.layout_table(area, alignments, header, rows),
        }
    }

    fn layout_list(&mut self, area: LayoutBox, start: Option<u64>, items: &[ListItem]) -> f32 {
        let LayoutBox { x, y, width, depth, color } = area;
        if items.is_empty() {
            return 0.0;
        }
        let body_style = self.palette.body_style;
        let line_h = line_height(self.canvas, &body_style);
        let has_tasks = items.iter().any(|it| it.checked.is_some());
        let gutter = if let Some(n0) = start {
            if has_tasks {
                20.0
            } else {
                let last = n0.saturating_add(items.len().saturating_sub(1) as u64);
                let m = self.canvas.measure_text(&format!("{last}."), &body_style).x;
                (m + 8.0).max(20.0)
            }
        } else {
            20.0
        };
        let tight = items.iter().all(|it| it.blocks.len() <= 1);
        let gap = if tight { self.palette.space_xs } else { self.palette.space_sm };
        let inner_x = x + gutter;
        let inner_w = (width - gutter).max(1.0);
        let mut cy = y;

        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                cy += gap;
            }
            if let Some(checked) = item.checked {
                let box_rect = Rect::new(x + 2.0, cy + (line_h - 14.0) * 0.5, 14.0, 14.0);
                if checked {
                    self.cmds.push(DrawCmd::FillRRect { rect: box_rect, radius: 3.0, color: self.palette.checkbox_on });
                    self.cmds.push(DrawCmd::Glyph {
                        glyph: CHECK_GLYPH,
                        rect: box_rect,
                        size: 10.0,
                        color: self.palette.checkbox_tick,
                    });
                } else {
                    self.cmds.push(DrawCmd::FillRRect {
                        rect: box_rect,
                        radius: 3.0,
                        color: self.palette.checkbox_off_bg,
                    });
                    self.cmds.push(DrawCmd::StrokeRRect {
                        rect: box_rect,
                        radius: 3.0,
                        width: 1.0,
                        color: self.palette.checkbox_off_border,
                    });
                }
            } else if let Some(n0) = start {
                let label = format!("{}.", n0 + i as u64);
                self.cmds.push(DrawCmd::Text {
                    text: label,
                    rect: Rect::new(x, cy, gutter - 6.0, line_h),
                    style: body_style,
                    color: self.palette.muted,
                    opts: TextOpts { align: TextAlign::End, ellipsis: false },
                });
            } else {
                let bullet = match depth % 3 {
                    0 => "\u{2022}",
                    1 => "\u{25E6}",
                    _ => "\u{25AA}",
                };
                self.cmds.push(DrawCmd::Text {
                    text: bullet.to_string(),
                    rect: Rect::new(x, cy, gutter, line_h),
                    style: body_style,
                    color: self.palette.muted,
                    opts: TextOpts { align: TextAlign::Center, ellipsis: false },
                });
            }
            let item_area = LayoutBox { x: inner_x, y: cy, width: inner_w, depth: depth + 1, color };
            let item_h = self.layout_item_blocks(&item.blocks, item_area, gap);
            cy += item_h.max(line_h);
        }
        cy - y
    }

    fn layout_item_blocks(&mut self, blocks: &[Block], area: LayoutBox, gap: f32) -> f32 {
        let mut cy = area.y;
        for (i, b) in blocks.iter().enumerate() {
            if i > 0 {
                cy += gap;
            }
            cy += self.layout_block(b, area.with_y(cy));
        }
        cy - area.y
    }

    fn layout_code_block(&mut self, x: f32, y: f32, width: f32, lang: Option<&str>, code: &str) -> f32 {
        let width = width.max(40.0);
        let copy_label = tr("Copy");
        let copy_style = TextStyle { size: self.palette.tiny_style.size, weight: 500, mono: false };
        let copy_text_w = self.canvas.measure_text(copy_label, &copy_style).x;
        let copy_btn_w = 8.0 + 14.0 + 4.0 + copy_text_w + 8.0;
        let copy_btn_h = 20.0;

        let code_style = TextStyle { size: self.palette.caption_style.size, weight: 400, mono: true };
        let inner_w = (width - 2.0 * CODE_PAD_X).max(1.0);
        // Each source line keeps what a wrap removed, so copied code reads as written.
        let mut wrapped = Vec::new();
        for raw in code.split('\n') {
            self.flow += 1;
            let mut rest = raw;
            for line in wrap_code_lines(raw, inner_w, &code_style, self.canvas) {
                let skipped = rest.trim_start();
                let spaced = !line.starts_with(char::is_whitespace) && skipped.len() < rest.len();
                let join = if spaced { " " } else { "" };
                rest = if spaced { skipped } else { rest };
                rest = rest.get(line.len()..).unwrap_or_default();
                wrapped.push((self.flow, join, line));
            }
        }
        let code_lh = line_height(self.canvas, &code_style);
        let body_h = CODE_PAD_Y * 2.0 + wrapped.len() as f32 * code_lh;
        let total_h = CODE_HEADER_H + body_h;
        let card = Rect::new(x, y, width, total_h);

        self.cmds.push(DrawCmd::FillRRect { rect: card, radius: self.palette.radius_lg, color: self.palette.code_block_bg });
        self.cmds.push(DrawCmd::PushClip { rect: card, radius: self.palette.radius_lg });
        self.cmds.push(DrawCmd::FillRRect {
            rect: Rect::new(x, y, width, CODE_HEADER_H),
            radius: 0.0,
            color: self.palette.code_header_bg,
        });
        self.cmds.push(DrawCmd::FillRRect {
            rect: Rect::new(x, y + CODE_HEADER_H - 1.0, width, 1.0),
            radius: 0.0,
            color: self.palette.line,
        });

        let lang_label = lang.map(str::to_uppercase).unwrap_or_else(|| "CODE".to_string());
        let lang_style = TextStyle { size: self.palette.tiny_style.size, weight: 600, mono: true };
        let lang_w = (width - copy_btn_w - 28.0).max(0.0);
        self.cmds.push(DrawCmd::Text {
            text: lang_label,
            rect: Rect::new(x + CODE_PAD_X, y, lang_w, CODE_HEADER_H),
            style: lang_style,
            color: self.palette.muted,
            opts: TextOpts { align: TextAlign::Start, ellipsis: true },
        });

        let copy_rect =
            Rect::new(x + width - 8.0 - copy_btn_w, y + (CODE_HEADER_H - copy_btn_h) * 0.5, copy_btn_w, copy_btn_h);
        if self.palette.copy_bg.a > 0.0 {
            self.cmds.push(DrawCmd::FillRRect { rect: copy_rect, radius: 4.0, color: self.palette.copy_bg });
        }
        self.cmds.push(DrawCmd::Glyph {
            glyph: COPY_GLYPH,
            rect: Rect::new(copy_rect.x + 8.0, copy_rect.y, 14.0, copy_rect.h),
            size: 12.0,
            color: self.palette.muted,
        });
        self.cmds.push(DrawCmd::Text {
            text: copy_label.to_string(),
            rect: Rect::new(copy_rect.x + 26.0, copy_rect.y, copy_text_w, copy_rect.h),
            style: copy_style,
            color: self.palette.muted,
            opts: TextOpts { align: TextAlign::Start, ellipsis: false },
        });
        self.hits.push(MarkdownHit::CopyCode {
            rect: copy_rect,
            code: code.to_string(),
            lang: lang.unwrap_or("").to_string(),
        });

        let mut ly = y + CODE_HEADER_H + CODE_PAD_Y;
        for (flow, wrap, line) in wrapped {
            let rect = Rect::new(x + CODE_PAD_X, ly, inner_w, code_lh);
            let used = self.canvas.measure_text(&line, &code_style).x;
            self.runs.push(Run {
                rect: Rect::new(rect.x, ly, used, code_lh),
                text: line.clone(),
                style: code_style,
                flow,
                wrap,
            });
            if !line.is_empty() {
                self.cmds.push(DrawCmd::Text {
                    text: line,
                    rect: Rect::new(x + CODE_PAD_X, ly, inner_w, code_lh),
                    style: code_style,
                    color: self.palette.code_text,
                    opts: TextOpts { align: TextAlign::Start, ellipsis: false },
                });
            }
            ly += code_lh;
        }
        self.cmds.push(DrawCmd::PopClip);
        self.cmds.push(DrawCmd::StrokeRRect {
            rect: card,
            radius: self.palette.radius_lg,
            width: 1.0,
            color: self.palette.border,
        });
        total_h
    }

    fn layout_table(
        &mut self,
        area: LayoutBox,
        alignments: &[TableAlign],
        header: &[Vec<Inline>],
        rows: &[Vec<Vec<Inline>>],
    ) -> f32 {
        let LayoutBox { x, y, width, color, .. } = area;
        let cols = alignments
            .len()
            .max(header.len())
            .max(rows.iter().map(Vec::len).max().unwrap_or(0));
        if cols == 0 {
            return 0.0;
        }
        let head_style = TextStyle { size: self.palette.caption_style.size, weight: 600, mono: false };
        let cell_style = self.palette.caption_style;
        let pad_total = CELL_PAD_X * 2.0;

        let mut nat_w = vec![0.0f32; cols];
        let mut min_w = vec![0.0f32; cols];
        for (c, cell) in header.iter().enumerate() {
            let (nw, mw) = cell_widths(cell, &head_style, self.canvas);
            nat_w[c] = nat_w[c].max(nw + pad_total);
            min_w[c] = min_w[c].max((mw + pad_total).min(100.0));
        }
        for row in rows {
            for (c, cell) in row.iter().enumerate() {
                let (nw, mw) = cell_widths(cell, &cell_style, self.canvas);
                nat_w[c] = nat_w[c].max(nw + pad_total);
                min_w[c] = min_w[c].max((mw + pad_total).min(100.0));
            }
        }
        for c in 0..cols {
            nat_w[c] = nat_w[c].max(pad_total + 12.0);
            min_w[c] = min_w[c].max(pad_total + 12.0);
        }

        let col_w = distribute_table_columns(&nat_w, &min_w, width);
        let table_w: f32 = col_w.iter().sum();

        let head_lh = line_height(self.canvas, &head_style);
        let cell_lh = line_height(self.canvas, &cell_style);

        let head_wrapped: Vec<Vec<WrappedLine>> = if header.is_empty() {
            Vec::new()
        } else {
            (0..cols)
                .map(|c| {
                    let inner = (col_w[c] - pad_total).max(1.0);
                    let cell = header.get(c).map(Vec::as_slice).unwrap_or(&[]);
                    wrap_inlines(cell, inner, &head_style, self.canvas)
                })
                .collect()
        };
        let head_h = if head_wrapped.is_empty() {
            0.0
        } else {
            head_wrapped
                .iter()
                .map(|ls| ls.iter().map(|l| l.height).sum::<f32>().max(head_lh))
                .fold(0.0f32, f32::max)
                + CELL_PAD_Y * 2.0
        };

        let mut body_wrapped = Vec::with_capacity(rows.len());
        let mut body_heights = Vec::with_capacity(rows.len());
        for row in rows {
            let mut cells = Vec::with_capacity(cols);
            let mut max_h = cell_lh;
            for (c, cw) in col_w.iter().enumerate() {
                let inner = (cw - pad_total).max(1.0);
                let cell = row.get(c).map(Vec::as_slice).unwrap_or(&[]);
                let ls = wrap_inlines(cell, inner, &cell_style, self.canvas);
                let h = ls.iter().map(|l| l.height).sum::<f32>().max(cell_lh);
                max_h = max_h.max(h);
                cells.push(ls);
            }
            body_wrapped.push(cells);
            body_heights.push(max_h + CELL_PAD_Y * 2.0);
        }

        let total_h = head_h + body_heights.iter().sum::<f32>();
        let table_rect = Rect::new(x, y, table_w, total_h);
        self.cmds.push(DrawCmd::FillRRect {
            rect: table_rect,
            radius: self.palette.radius_md,
            color: self.palette.code_block_bg,
        });
        self.cmds.push(DrawCmd::PushClip { rect: table_rect, radius: self.palette.radius_md });

        let mut cy = y;
        if head_h > 0.0 {
            self.cmds.push(DrawCmd::FillRRect {
                rect: Rect::new(x, cy, table_w, head_h),
                radius: 0.0,
                color: self.palette.table_head_bg,
            });
            let mut cx = x;
            for (c, cw) in col_w.iter().enumerate() {
                let align = alignments.get(c).copied().unwrap_or(TableAlign::Left);
                let inner_w = (*cw - pad_total).max(0.0);
                self.emit_lines(
                    &head_wrapped[c],
                    cx + CELL_PAD_X,
                    cy + CELL_PAD_Y,
                    inner_w,
                    align,
                    self.palette.text_strong,
                );
                cx += *cw;
            }
            cy += head_h;
        }

        for (r_idx, cells) in body_wrapped.iter().enumerate() {
            if r_idx > 0 || head_h > 0.0 {
                self.cmds.push(DrawCmd::FillRRect {
                    rect: Rect::new(x, cy, table_w, 1.0),
                    radius: 0.0,
                    color: self.palette.line,
                });
            }
            let rh = body_heights[r_idx];
            let mut cx = x;
            for (c, cw) in col_w.iter().enumerate() {
                let align = alignments.get(c).copied().unwrap_or(TableAlign::Left);
                let inner_w = (*cw - pad_total).max(0.0);
                self.emit_lines(&cells[c], cx + CELL_PAD_X, cy + CELL_PAD_Y, inner_w, align, color);
                cx += *cw;
            }
            cy += rh;
        }

        self.cmds.push(DrawCmd::PopClip);
        self.cmds.push(DrawCmd::StrokeRRect {
            rect: table_rect,
            radius: self.palette.radius_md,
            width: 1.0,
            color: self.palette.border,
        });
        total_h
    }
}

fn distribute_table_columns(nat_w: &[f32], min_w: &[f32], width: f32) -> Vec<f32> {
    let sum_nat: f32 = nat_w.iter().sum();
    if sum_nat <= width {
        return nat_w.to_vec();
    }
    let avail = width.max(nat_w.len() as f32 * 24.0);
    let floor: Vec<f32> = nat_w.iter().zip(min_w.iter()).map(|(n, m)| n.min(*m)).collect();
    let sum_floor: f32 = floor.iter().sum();
    if sum_floor >= avail {
        let scale = if sum_floor > 0.0 { avail / sum_floor } else { 1.0 };
        return floor.into_iter().map(|f| f * scale).collect();
    }
    let extra = avail - sum_floor;
    let total_excess: f32 = nat_w.iter().zip(floor.iter()).map(|(n, f)| (n - f).max(0.0)).sum();
    if total_excess <= 0.0 {
        return floor;
    }
    nat_w
        .iter()
        .zip(floor.iter())
        .map(|(n, f)| f + extra * (n - f).max(0.0) / total_excess)
        .collect()
}

pub(crate) fn compute_layout(blocks: &[TopBlock], width: f32, theme: &Theme, canvas: &mut dyn Canvas) -> LaidOut {
    let width = width.max(1.0);
    let mut ctx = LayoutCtx::new(theme, canvas);
    let plain_blocks: Vec<&Block> = blocks.iter().map(|tb| &tb.block).collect();
    let mut cy = 0.0;
    let text_color = ctx.palette.text;
    for (i, block) in plain_blocks.into_iter().enumerate() {
        if i > 0 {
            cy += BLOCK_GAP;
            if matches!(block, Block::Heading { .. }) {
                cy += HEADING_EXTRA_TOP;
            }
        }
        cy += ctx.layout_block(block, LayoutBox { x: 0.0, y: cy, width, depth: 0, color: text_color });
    }
    LaidOut {
        width_bits: width.to_bits(),
        theme_sig: theme_signature(theme),
        height: cy,
        cmds: ctx.cmds,
        hits: ctx.hits,
        runs: ctx.runs,
    }
}
