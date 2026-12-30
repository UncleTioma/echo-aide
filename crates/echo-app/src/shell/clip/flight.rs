//! The small card that flies from the pointer to the pill. One visual on the bar's click-through
//! window: no window, focus or clicks of its own, and nothing left when it landed.

use std::time::{Duration, Instant};

use echo_gfx::{
    anim::compositor_params,
    windows::{
        core::{h, Interface, Result},
        Foundation::{IReference, PropertyValue, TimeSpan},
        UI::Composition::{ContainerVisual, SpriteVisual, Visual},
    },
    Gfx, Surface,
};
use echo_motion::Spring;
use echo_ui::{Input, Rect, Session, TextAlign, TextOpts, Theme, Ui};
use windows_numerics::{Vector2, Vector3};

use super::pill::BarCard;
use crate::shell::canvas::{replay, PainterCanvas};
use crate::shell::lucide;

const PICTURE: (f32, f32) = (150.0, 100.0);
const LABEL: (f32, f32) = (190.0, 40.0);
/// The spring has settled and the fade is over.
const LIFE: Duration = Duration::from_millis(650);

pub struct Flight {
    visual: SpriteVisual,
    _surface: Surface,
    ends: Instant,
}

/// Size of the card in DIPs.
fn size(picture: Option<(u32, u32)>) -> (f32, f32) {
    let Some((w, h)) = picture else { return LABEL };
    let (w, h) = (w.max(1) as f32, h.max(1) as f32);
    let k = (PICTURE.0 / w).min(PICTURE.1 / h);
    ((w * k).max(24.0), (h * k).max(24.0))
}

pub fn draw(ui: &mut Ui<'_, ()>, r: Rect, card: &BarCard) {
    let t = ui.theme();
    ui.fill(r, 10.0, t.popup_solid);
    match &card.thumb {
        Some((id, _)) => ui.clip(r, 10.0, |ui| ui.image(*id, r)),
        None => {
            lucide::draw(ui, card.icon(), Rect::new(r.x + 8.0, r.y, 24.0, r.h), 18.0, t.icon);
            let at = Rect::new(r.x + 38.0, r.y, r.w - 48.0, r.h);
            let opts = TextOpts { align: TextAlign::Start, ellipsis: true };
            ui.draw_text(&card.label, at, &t.font_label, t.text, opts);
        }
    }
    ui.stroke(r, 10.0, 1.5, t.accent);
}

impl Flight {
    /// `from` and `to` are pixels of the bar's window.
    pub fn start(
        gfx: &Gfx,
        root: &ContainerVisual,
        card: &BarCard,
        (theme, scale): (&Theme, f32),
        from: (f32, f32),
        to: (f32, f32),
    ) -> Result<Flight> {
        let (w, h) = size(card.thumb.as_ref().map(|t| t.1.size()));
        let mut surface = Surface::new(gfx, w, h, scale)?;
        let mut ops = echo_ui::RecordingCanvas::new();
        let bounds = Rect::new(0.0, 0.0, w, h);
        Session::<()>::new().paint(&mut ops, theme, scale, &Input::default(), &[], bounds, |ui| {
            draw(ui, Rect::new(1.0, 1.0, w - 2.0, h - 2.0), card);
        });
        let images = card.thumb.iter().cloned().collect();
        surface.paint(gfx, move |p| {
            p.clear();
            let mut canvas = PainterCanvas::new(p).with_images(&images);
            replay(&ops.ops, &mut canvas);
            canvas.error.map_or(Ok(()), Err)
        })?;
        let px = surface.size_px();
        let (pw, ph) = (px.0 as f32, px.1 as f32);
        let compositor = gfx.compositor();
        let visual = compositor.CreateSpriteVisual()?;
        visual.SetBrush(&surface.brush(gfx)?)?;
        let base = visual.cast::<Visual>()?;
        base.SetSize(Vector2 { X: pw, Y: ph })?;
        base.SetCenterPoint(Vector3 { X: pw / 2.0, Y: ph / 2.0, Z: 0.0 })?;
        let start = (from.0 - pw / 2.0, from.1 - ph / 2.0);
        base.SetOffset(Vector3 { X: start.0, Y: start.1, Z: 0.0 })?;
        root.Children()?.InsertAtTop(&visual)?;

        let (damping, period) = compositor_params(Spring::CALM);
        let small = (36.0 * scale / ph).min(1.0);
        for (name, start, end) in [
            (h!("Offset.X"), start.0, to.0 - pw / 2.0),
            (h!("Offset.Y"), start.1, to.1 - ph / 2.0),
            (h!("Scale.X"), 1.0, small),
            (h!("Scale.Y"), 1.0, small),
        ] {
            // A spring from a value to the same value must never be started.
            if (start - end).abs() < 0.01 {
                continue;
            }
            let a = compositor.CreateSpringScalarAnimation()?;
            a.SetInitialValue(&single(start)?)?;
            a.SetFinalValue(&single(end)?)?;
            a.SetDampingRatio(damping)?;
            a.SetPeriod(period)?;
            base.StartAnimation(name, &a)?;
        }
        let fade = compositor.CreateScalarKeyFrameAnimation()?;
        fade.InsertKeyFrame(0.0, 1.0)?;
        fade.InsertKeyFrame(0.65, 1.0)?;
        fade.InsertKeyFrame(1.0, 0.0)?;
        fade.SetDuration(TimeSpan { Duration: 5_200_000 })?;
        base.StartAnimation(h!("Opacity"), &fade)?;
        Ok(Flight { visual, _surface: surface, ends: Instant::now() + LIFE })
    }

    pub fn left(&self) -> Duration {
        self.ends.saturating_duration_since(Instant::now())
    }

    pub fn end(self, root: &ContainerVisual) -> Result<()> {
        root.Children()?.Remove(&self.visual)
    }
}

fn single(v: f32) -> Result<IReference<f32>> {
    PropertyValue::CreateSingle(v)?.cast()
}
