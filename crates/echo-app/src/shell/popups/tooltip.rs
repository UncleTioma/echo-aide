//! The bar's hover tooltip: the old bar's native bubble, drawn as one visual of its own on the screen's
//! click-through window, so it takes neither the focus nor clicks.

use echo_gfx::windows::core::{Interface, Result};
use echo_gfx::{
    windows::UI::Composition::{ContainerVisual, SpriteVisual, Visual},
    Gfx, Surface,
};
use echo_ui::{Canvas, Color, Rect, TextAlign, TextOpts, TextStyle, ThemeKind};
use windows_numerics::{Vector2, Vector3};

use crate::shell::canvas::{text_style, PainterCanvas};

/// Height of the one-line bubble: 1 px border, 4 above and below the text.
const HEIGHT: f32 = 25.0;
const PAD_X: f32 = 8.0;
/// Longer texts (news titles) are cut with an ellipsis.
const MAX_WIDTH: f32 = 480.0;

fn style() -> TextStyle {
    TextStyle::new(12.0, 400)
}

/// Bubble size in DIPs for a text `width` wide.
pub fn size(width: f32) -> (f32, f32) {
    ((width.ceil() + 2.0 * PAD_X).min(MAX_WIDTH), HEIGHT)
}

/// Square corners, one-pixel light border on a dark fill; inverted for the light theme.
pub fn paint(canvas: &mut dyn Canvas, r: Rect, text: &str, theme: ThemeKind) {
    let (fill, border, ink) = match theme {
        ThemeKind::Light => (0xffffff, 0x575757, 0x1b1b1b),
        _ => (0x292929, 0xffffff, 0xffffff),
    };
    canvas.fill_rrect(r, 0.0, Color::hex(fill, 1.0));
    canvas.stroke_rrect(r, 0.0, 1.0, Color::hex(border, 1.0));
    let inner = Rect::new(r.x + PAD_X, r.y, r.w - 2.0 * PAD_X, r.h);
    canvas.text(text, inner, &style(), Color::hex(ink, 1.0), TextOpts { align: TextAlign::Center, ellipsis: true });
}

/// The bubble on screen; holds nothing while hidden.
#[derive(Default)]
pub struct Bubble {
    shown: Option<(SpriteVisual, Surface, String)>,
}

impl Bubble {
    /// Shows `text`; `origin` places a bubble of the given pixel size. An unchanged text stays put.
    pub fn show(
        &mut self,
        gfx: &Gfx,
        root: &ContainerVisual,
        (theme, scale): (ThemeKind, f32),
        text: &str,
        origin: impl FnOnce((f32, f32)) -> (f32, f32),
    ) -> Result<()> {
        if self.shown.as_ref().is_some_and(|s| s.2 == text) {
            return Ok(());
        }
        self.hide(root)?;
        let measured = gfx.measure_text(text, &text_style(&style(), TextAlign::Start))?;
        let (w, h) = size(measured.width);
        let mut surface = Surface::new(gfx, w, h, scale)?;
        let owned = text.to_owned();
        surface.paint(gfx, move |p| {
            p.clear();
            let mut canvas = PainterCanvas::new(p);
            paint(&mut canvas, Rect::new(0.0, 0.0, w, h), &owned, theme);
            canvas.error.map_or(Ok(()), Err)
        })?;
        let px = surface.size_px();
        let (x, y) = origin((px.0 as f32, px.1 as f32));
        let visual = gfx.compositor().CreateSpriteVisual()?;
        visual.SetBrush(&surface.brush(gfx)?)?;
        let base = visual.cast::<Visual>()?;
        base.SetSize(Vector2 { X: px.0 as f32, Y: px.1 as f32 })?;
        base.SetOffset(Vector3 { X: x, Y: y, Z: 0.0 })?;
        root.Children()?.InsertAtTop(&visual)?;
        self.shown = Some((visual, surface, text.to_owned()));
        Ok(())
    }

    pub fn hide(&mut self, root: &ContainerVisual) -> Result<()> {
        if let Some((visual, ..)) = self.shown.take() {
            root.Children()?.Remove(&visual)?;
        }
        Ok(())
    }
}
