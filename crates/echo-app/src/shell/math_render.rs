//! `--render math out.png [light] [scale=1.5]`: the chat formula fixture through the markdown renderer.
use super::canvas::PainterCanvas;
use echo_core::math::chat_formulas;
use echo_ui::{Canvas, Markdown, Point, Theme};
use std::path::Path;

const COLUMN: f32 = 480.0;
const MARGIN: f32 = 24.0;

/// The fixture in two columns, the last one ending with inline math and the code fallback.
fn columns() -> [String; 2] {
    let all: Vec<_> = chat_formulas().collect();
    let mut out = [String::new(), String::new()];
    for (i, (name, tex)) in all.iter().enumerate() {
        let column = &mut out[i * 2 / all.len()];
        column.push_str(&format!("**{}. {name}**\n\n$${tex}$$\n\n", i + 1));
    }
    out[1].push_str(
        "---\n\nInline: the roots of \\(ax^2+bx+c=0\\) need $\\Delta = b^2-4ac \\ge 0$; \
         a half is $\\frac{1}{2}$, the price is $5.\n\nUnsupported stays code: $\\tikz{x}$",
    );
    out
}

pub fn run(path: &Path, theme: &Theme, scale: f32) -> Result<(), String> {
    let mut docs = columns().map(|src| Markdown::parse(&src));
    let width = COLUMN * 2.0 + MARGIN * 3.0;
    let mut height = 0.0f32;
    // A first pass only to learn the height.
    echo_gfx::render_png(1.0, 1.0, scale, None, |p| {
        let mut canvas = PainterCanvas::new(p);
        for doc in &mut docs {
            height = height.max(doc.layout(COLUMN, theme, &mut canvas));
        }
        canvas.error.map_or(Ok(()), Err)
    })
    .map_err(|e| e.to_string())?;
    let bg = theme.popup_solid;
    let background = echo_gfx::Color::rgba(bg.r, bg.g, bg.b, 1.0);
    let bytes = echo_gfx::render_png(width, height + MARGIN * 2.0, scale, Some(background), |p| {
        let mut canvas = PainterCanvas::new(p);
        let canvas_ref: &mut dyn Canvas = &mut canvas;
        for (i, doc) in docs.iter().enumerate() {
            doc.paint(Point::new(MARGIN + i as f32 * (COLUMN + MARGIN), MARGIN), canvas_ref);
        }
        canvas.error.map_or(Ok(()), Err)
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}
