//! DirectWrite text: format and layout caches, measuring, ellipsis trimming, alignment,
//! multi-line wrap with a line limit, font fallback and icon glyphs.
use std::cell::RefCell;
use std::collections::HashMap;
use std::mem::ManuallyDrop;

use windows::core::{Interface, Result, BOOL, HSTRING};
use windows::Win32::Graphics::Direct2D::{D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT};
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteInlineObject, IDWriteTextFormat, IDWriteTextLayout, DWRITE_FONT_STRETCH_NORMAL,
    DWRITE_FONT_STYLE, DWRITE_FONT_STYLE_ITALIC, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT, DWRITE_LINE_METRICS,
    DWRITE_PARAGRAPH_ALIGNMENT, DWRITE_PARAGRAPH_ALIGNMENT_CENTER, DWRITE_PARAGRAPH_ALIGNMENT_FAR,
    DWRITE_PARAGRAPH_ALIGNMENT_NEAR, DWRITE_TEXT_ALIGNMENT, DWRITE_TEXT_ALIGNMENT_CENTER,
    DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING, DWRITE_TEXT_METRICS, DWRITE_TRIMMING,
    DWRITE_TRIMMING_GRANULARITY_CHARACTER, DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP,
};
use windows_numerics::Vector2;

use crate::lru::Lru;
use crate::painter::{Color, Painter, Rect};

pub const FORMAT_CACHE_CAP: usize = 48;
pub const LAYOUT_CACHE_CAP: usize = 1024;

/// Icon font family; falls back to Segoe MDL2 Assets on systems without it.
pub const ICON_FONT: &str = "Segoe Fluent Icons";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum VAlign {
    Top,
    Middle,
    Bottom,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    pub family: &'static str,
    /// Size in DIPs.
    pub size: f32,
    /// 100..900 (400 regular, 600 semibold).
    pub weight: u16,
    pub italic: bool,
    pub align: Align,
    pub valign: VAlign,
    /// 1 = single line, trimmed with "…"; N > 1 = wrap, at most N lines, last one trimmed;
    /// 0 = wrap without a limit.
    pub max_lines: u32,
}

impl Default for TextStyle {
    fn default() -> Self {
        TextStyle {
            family: "Segoe UI Variable",
            size: 14.0,
            weight: 600,
            italic: false,
            align: Align::Left,
            valign: VAlign::Middle,
            max_lines: 1,
        }
    }
}

impl TextStyle {
    pub fn new(size: f32) -> TextStyle {
        TextStyle { size, ..TextStyle::default() }
    }

    pub fn weight(mut self, w: u16) -> TextStyle {
        self.weight = w;
        self
    }

    pub fn align(mut self, a: Align) -> TextStyle {
        self.align = a;
        self
    }

    pub fn valign(mut self, v: VAlign) -> TextStyle {
        self.valign = v;
        self
    }

    pub fn lines(mut self, n: u32) -> TextStyle {
        self.max_lines = n;
        self
    }

    pub fn italic(mut self) -> TextStyle {
        self.italic = true;
        self
    }

    pub fn family(mut self, f: &'static str) -> TextStyle {
        self.family = f;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextMetrics {
    pub width: f32,
    pub height: f32,
    pub lines: u32,
}

/// Families to try, in order, for a requested family.
pub(crate) fn family_chain(name: &str) -> Vec<&str> {
    match name {
        "Segoe UI Variable" => vec!["Segoe UI Variable", "Segoe UI"],
        "Segoe Fluent Icons" => vec!["Segoe Fluent Icons", "Segoe MDL2 Assets"],
        other => vec![other, "Segoe UI"],
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct FormatKey {
    family: String,
    size: u32,
    weight: u16,
    italic: bool,
}

struct FormatEntry {
    format: IDWriteTextFormat,
    ellipsis: IDWriteInlineObject,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct LayoutKey {
    text: String,
    fmt: FormatKey,
    align: Align,
    valign: VAlign,
    max_lines: u32,
    w: u32,
    h: u32,
}

#[derive(Clone)]
struct LayoutEntry {
    layout: IDWriteTextLayout,
    /// Extra vertical offset when a line limit shrank the layout box.
    dy: f32,
}

struct TextCache {
    factory: usize,
    families: HashMap<&'static str, String>,
    formats: Lru<FormatKey, FormatEntry>,
    layouts: Lru<LayoutKey, LayoutEntry>,
}

impl TextCache {
    fn new(factory: usize) -> TextCache {
        TextCache {
            factory,
            families: HashMap::new(),
            formats: Lru::new(FORMAT_CACHE_CAP),
            layouts: Lru::new(LAYOUT_CACHE_CAP),
        }
    }
}

// Never dropped by the TLS destructor, see `painter::SHARED`.
thread_local! {
    static CACHE: ManuallyDrop<RefCell<Option<TextCache>>> = const { ManuallyDrop::new(RefCell::new(None)) };
}

pub(crate) fn release_thread_caches() {
    CACHE.with(|c| *c.borrow_mut() = None);
}

/// (formats, layouts) currently cached on this thread; for tests and diagnostics.
pub fn cache_sizes() -> (usize, usize) {
    CACHE.with(|c| c.borrow().as_ref().map_or((0, 0), |c| (c.formats.len(), c.layouts.len())))
}

fn family_exists(dwrite: &IDWriteFactory, name: &str) -> bool {
    // SAFETY: out pointers are valid locals; the collection is released on drop.
    unsafe {
        let mut coll = None;
        if dwrite.GetSystemFontCollection(&mut coll, false).is_err() {
            return false;
        }
        let Some(coll) = coll else { return false };
        let (mut idx, mut exists) = (0u32, BOOL(0));
        coll.FindFamilyName(&HSTRING::from(name), &mut idx, &mut exists).is_ok() && exists.as_bool()
    }
}

fn resolve_family(cache: &mut TextCache, dwrite: &IDWriteFactory, name: &'static str) -> String {
    if let Some(f) = cache.families.get(name) {
        return f.clone();
    }
    let chain = family_chain(name);
    let found = chain.iter().find(|f| family_exists(dwrite, f)).copied().unwrap_or(chain[chain.len() - 1]);
    cache.families.insert(name, found.to_string());
    found.to_string()
}

/// The icon font that is actually installed (checked once per thread).
pub fn icon_font(dwrite: &IDWriteFactory) -> String {
    with_cache(dwrite, |c| resolve_family(c, dwrite, ICON_FONT))
}

fn with_cache<T>(dwrite: &IDWriteFactory, f: impl FnOnce(&mut TextCache) -> T) -> T {
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        let key = dwrite.as_raw() as usize;
        if c.as_ref().is_none_or(|t| t.factory != key) {
            *c = Some(TextCache::new(key));
        }
        f(c.as_mut().expect("just set"))
    })
}

fn format_for(
    cache: &mut TextCache,
    dwrite: &IDWriteFactory,
    style: &TextStyle,
) -> Result<(FormatKey, IDWriteTextFormat, IDWriteInlineObject)> {
    let family = resolve_family(cache, dwrite, style.family);
    let key = FormatKey { family, size: style.size.to_bits(), weight: style.weight, italic: style.italic };
    if let Some(e) = cache.formats.get(&key) {
        return Ok((key, e.format.clone(), e.ellipsis.clone()));
    }
    let slant: DWRITE_FONT_STYLE = if style.italic { DWRITE_FONT_STYLE_ITALIC } else { DWRITE_FONT_STYLE_NORMAL };
    // SAFETY: plain factory calls with valid strings.
    let (format, ellipsis) = unsafe {
        let format = dwrite.CreateTextFormat(
            &HSTRING::from(key.family.as_str()),
            None,
            DWRITE_FONT_WEIGHT(style.weight as i32),
            slant,
            DWRITE_FONT_STRETCH_NORMAL,
            style.size,
            &HSTRING::from("en-us"),
        )?;
        let ellipsis = dwrite.CreateEllipsisTrimmingSign(&format)?;
        (format, ellipsis)
    };
    cache.formats.insert(key.clone(), FormatEntry { format: format.clone(), ellipsis: ellipsis.clone() });
    Ok((key, format, ellipsis))
}

fn layout_for(dwrite: &IDWriteFactory, text: &str, style: &TextStyle, w: f32, h: f32) -> Result<LayoutEntry> {
    with_cache(dwrite, |cache| {
        let (fmt, format, ellipsis) = format_for(cache, dwrite, style)?;
        let key = LayoutKey {
            text: text.to_string(),
            fmt,
            align: style.align,
            valign: style.valign,
            max_lines: style.max_lines,
            w: w.to_bits(),
            h: h.to_bits(),
        };
        if let Some(e) = cache.layouts.get(&key) {
            return Ok(e.clone());
        }
        let entry = build_layout(dwrite, text, style, &format, &ellipsis, w, h)?;
        cache.layouts.insert(key, entry.clone());
        Ok(entry)
    })
}

fn build_layout(
    dwrite: &IDWriteFactory,
    text: &str,
    style: &TextStyle,
    format: &IDWriteTextFormat,
    ellipsis: &IDWriteInlineObject,
    w: f32,
    h: f32,
) -> Result<LayoutEntry> {
    let wide: Vec<u16> = text.encode_utf16().collect();
    let frac = match style.valign {
        VAlign::Top => 0.0,
        VAlign::Middle => 0.5,
        VAlign::Bottom => 1.0,
    };
    // SAFETY: factory/layout calls on live objects with valid pointers.
    unsafe {
        let layout = dwrite.CreateTextLayout(&wide, format, w, h)?;
        layout.SetTextAlignment(match style.align {
            Align::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
            Align::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
            Align::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
        } as DWRITE_TEXT_ALIGNMENT)?;
        let para: DWRITE_PARAGRAPH_ALIGNMENT = match style.valign {
            VAlign::Top => DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
            VAlign::Middle => DWRITE_PARAGRAPH_ALIGNMENT_CENTER,
            VAlign::Bottom => DWRITE_PARAGRAPH_ALIGNMENT_FAR,
        };
        layout.SetParagraphAlignment(para)?;
        layout.SetWordWrapping(if style.max_lines == 1 {
            DWRITE_WORD_WRAPPING_NO_WRAP
        } else {
            DWRITE_WORD_WRAPPING_WRAP
        })?;
        let trimming =
            DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 };
        layout.SetTrimming(&trimming, ellipsis)?;

        let mut dy = 0.0;
        if style.max_lines > 1 {
            let mut m = DWRITE_TEXT_METRICS::default();
            layout.GetMetrics(&mut m)?;
            if m.lineCount > style.max_lines {
                // Limit the box to N lines so DirectWrite trims the last visible one.
                let mut lines = vec![DWRITE_LINE_METRICS::default(); m.lineCount as usize];
                let mut n = 0u32;
                layout.GetLineMetrics(Some(&mut lines), &mut n)?;
                let keep: f32 = lines.iter().take(style.max_lines as usize).map(|l| l.height).sum();
                layout.SetMaxHeight(keep)?;
                layout.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
                dy = (h - keep).max(0.0) * frac;
            }
        }
        Ok(LayoutEntry { layout, dy })
    }
}

const UNBOUNDED: f32 = 100_000.0;

impl Painter<'_> {
    /// Draws `text` inside `rect`: trimmed with "…", aligned, vertically placed, colour
    /// emoji on, clipped to `rect`.
    pub fn draw_text(&self, text: &str, rect: Rect, style: &TextStyle, color: Color) -> Result<()> {
        if text.is_empty() || rect.w <= 0.0 || rect.h <= 0.0 {
            return Ok(());
        }
        let e = layout_for(self.dwrite, text, style, rect.w, rect.h)?;
        let brush = self.solid(color)?;
        // SAFETY: layout and brush live through the call.
        unsafe {
            self.dc.DrawTextLayout(
                Vector2 { X: rect.x, Y: rect.y + e.dy },
                &e.layout,
                &brush,
                D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT | D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
        Ok(())
    }

    /// Size of `text` when laid out in `max_width` (None = unlimited) with `style`.
    pub fn measure_text(&self, text: &str, style: &TextStyle, max_width: Option<f32>) -> Result<TextMetrics> {
        measure_text(self.dwrite, text, style, max_width)
    }

    /// One icon glyph centred in `rect` (Segoe Fluent Icons, or MDL2 as fallback).
    pub fn draw_icon(&self, glyph: char, rect: Rect, size: f32, color: Color) -> Result<()> {
        let style = TextStyle {
            family: ICON_FONT,
            size,
            weight: 400,
            align: Align::Center,
            valign: VAlign::Middle,
            ..TextStyle::default()
        };
        let mut buf = [0u8; 4];
        self.draw_text(glyph.encode_utf8(&mut buf), rect, &style, color)
    }
}

/// Measures without a painter (e.g. layout code before painting).
pub fn measure_text(
    dwrite: &IDWriteFactory,
    text: &str,
    style: &TextStyle,
    max_width: Option<f32>,
) -> Result<TextMetrics> {
    if text.is_empty() {
        return Ok(TextMetrics { width: 0.0, height: 0.0, lines: 0 });
    }
    let e = layout_for(dwrite, text, style, max_width.unwrap_or(UNBOUNDED), UNBOUNDED)?;
    let mut m = DWRITE_TEXT_METRICS::default();
    // SAFETY: valid out pointer.
    unsafe { e.layout.GetMetrics(&mut m)? };
    // DirectWrite still counts the lines the limit cut off.
    let lines = if style.max_lines > 0 { m.lineCount.min(style.max_lines) } else { m.lineCount };
    Ok(TextMetrics { width: m.widthIncludingTrailingWhitespace, height: m.height, lines })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chains_end_in_installed_fonts() {
        assert_eq!(family_chain("Segoe UI Variable"), ["Segoe UI Variable", "Segoe UI"]);
        assert_eq!(family_chain("Segoe Fluent Icons"), ["Segoe Fluent Icons", "Segoe MDL2 Assets"]);
        assert_eq!(family_chain("Consolas"), ["Consolas", "Segoe UI"]);
    }

    #[test]
    fn trailing_whitespace_is_measured() {
        let gfx = crate::Gfx::new().expect("gfx");
        let style = TextStyle::new(14.0).weight(400);
        let plain = gfx.measure_text("hello", &style).unwrap();
        let spaced = gfx.measure_text("hello ", &style).unwrap();
        assert!(spaced.width > plain.width);
        let spaces = gfx.measure_text("   ", &style).unwrap();
        assert!(spaces.width > 0.0);
        for align in [Align::Center, Align::Right] {
            let aligned = gfx.measure_text("hello ", &style.clone().align(align)).unwrap();
            assert!((aligned.width - spaced.width).abs() < 0.01);
        }
    }
}
