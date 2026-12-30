//! Single runs in the math font, placed by baseline. `draw_text` cannot do this: Cambria Math's line box
//! is several times taller than its glyphs, so centring in a rect and clipping would lose them.
use windows::core::{Result, HSTRING};
use windows::Win32::Graphics::Direct2D::D2D1_DRAW_TEXT_OPTIONS_NONE;
use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteTextLayout, DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT_NORMAL,
    DWRITE_LINE_METRICS, DWRITE_TEXT_METRICS, DWRITE_WORD_WRAPPING_NO_WRAP,
};
use windows_numerics::{Matrix3x2, Vector2};

use crate::painter::{Color, Painter};

/// Falls back to Segoe UI through DirectWrite's own substitution if the font is missing.
pub const MATH_FONT: &str = "Cambria Math";

const BOX: f32 = 8192.0;

/// Advance width and ink extents around the baseline.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MathMetrics {
    pub width: f32,
    pub ascent: f32,
    pub descent: f32,
}

fn layout(dwrite: &IDWriteFactory, text: &str, size: f32) -> Result<(IDWriteTextLayout, f32)> {
    let wide: Vec<u16> = text.encode_utf16().collect();
    // SAFETY: factory and layout calls with valid strings and out pointers.
    unsafe {
        let format = dwrite.CreateTextFormat(
            &HSTRING::from(MATH_FONT),
            None,
            DWRITE_FONT_WEIGHT_NORMAL,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            &HSTRING::from("en-us"),
        )?;
        format.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
        let layout = dwrite.CreateTextLayout(&wide, &format, BOX, BOX)?;
        let mut lines = [DWRITE_LINE_METRICS::default(); 1];
        let mut count = 0;
        layout.GetLineMetrics(Some(&mut lines), &mut count)?;
        Ok((layout, lines[0].baseline))
    }
}

pub fn measure_math(dwrite: &IDWriteFactory, text: &str, size: f32) -> Result<MathMetrics> {
    let (layout, baseline) = layout(dwrite, text, size)?;
    let mut m = DWRITE_TEXT_METRICS::default();
    // SAFETY: live layout, valid out pointer.
    let ink = unsafe {
        layout.GetMetrics(&mut m)?;
        layout.GetOverhangMetrics()?
    };
    Ok(MathMetrics {
        width: m.widthIncludingTrailingWhitespace,
        ascent: (baseline + ink.top).max(0.0),
        descent: (BOX + ink.bottom - baseline).max(0.0),
    })
}

impl Painter<'_> {
    /// Draws `text` with its baseline at `y`, stretched vertically about the baseline by `y_scale`.
    pub fn draw_math(&self, text: &str, x: f32, y: f32, size: f32, y_scale: f32, color: Color) -> Result<()> {
        let (layout, baseline) = layout(self.dwrite(), text, size)?;
        let brush = self.solid(color)?;
        let dc = self.dc();
        // SAFETY: device context, layout and brush live through the calls; the transform is restored.
        unsafe {
            let mut old = Matrix3x2::default();
            dc.GetTransform(&mut old);
            let stretch = Matrix3x2 { M11: 1.0, M12: 0.0, M21: 0.0, M22: y_scale, M31: 0.0, M32: y * (1.0 - y_scale) };
            dc.SetTransform(&(stretch * old));
            let origin = Vector2 { X: x, Y: y - baseline };
            dc.DrawTextLayout(origin, &layout, &brush, D2D1_DRAW_TEXT_OPTIONS_NONE);
            dc.SetTransform(&old);
        }
        Ok(())
    }
}

impl crate::Gfx {
    pub fn measure_math(&self, text: &str, size: f32) -> Result<MathMetrics> {
        measure_math(self.dwrite(), text, size)
    }
}
