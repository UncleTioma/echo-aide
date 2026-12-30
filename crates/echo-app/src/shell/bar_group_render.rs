//! Offline picture of group moves in edit mode (`--render bar-edit-group`): the grip on hover,
//! a group in the air and one about to merge, on a top and a left bar.

use std::path::Path;

use echo_core::bar_edit::edit::{EditMsg, EditState};
use echo_ui::{Input, Point, Rect, Session, Theme};

use super::canvas::PainterCanvas;
use super::view::{self, BarData, Msg};

const LAYOUT: &str = r#"{"bar_layout":{"version":5,"main_screen":0,"entries":[
{"id":"start","type":"widget","at":0},{"id":"filesearch","type":"widget"},
{"id":"echo","type":"widget","at":0.5},
{"id":"cpu","type":"widget","at":1},{"id":"ram","type":"widget","joined":true},
{"id":"password","type":"widget"},{"id":"clock","type":"widget","variant":"digital"}]}}"#;

/// What one bar of the picture shows: the pointer over the last group, or that group dragged to
/// a fraction of the bar.
#[derive(Clone, Copy)]
enum Show {
    Hover,
    Drag(f32),
}

pub fn render(path: &Path, theme: &Theme, scale: f32, mut data: BarData) -> Result<(), String> {
    data.layout = echo_core::settings::import::parse(LAYOUT).settings.bar_layout;
    data.clock = "21:14".into();
    (data.readings.cpu, data.readings.ram) = (Some(18.0), Some(54.0));
    const LONG: f32 = 700.0;
    const THICK: f32 = 64.0;
    const STEP: f32 = 80.0;
    let shows = [Show::Hover, Show::Drag(0.27), Show::Drag(0.14)];
    let (w, h) = (LONG + 3.0 * STEP + 24.0, LONG.max(3.0 * STEP) + 16.0);
    let bg = echo_gfx::Color::rgba(0.1, 0.1, 0.11, 1.0);
    let bytes = echo_gfx::render_png(w, h, scale, Some(bg), |p| {
        let mut canvas = PainterCanvas::new(p).with_images(&data.images);
        for (vertical, strips) in [(false, shows), (true, shows)] {
            for (n, show) in strips.into_iter().enumerate() {
                let off = n as f32 * STEP;
                let strip = if vertical {
                    Rect::new(LONG + 24.0 + off, 8.0, THICK, LONG)
                } else {
                    Rect::new(8.0, 8.0 + off, LONG, THICK)
                };
                data.edit = Some(EditState::default());
                let mut session = Session::<Msg>::new();
                // Twice: the first pass only finds where the group is.
                let mut input = Input::default();
                for _ in 0..2 {
                    {
                        use echo_ui::Canvas;
                        canvas.fill_rrect(strip, 12.0, theme.bar_bg);
                    }
                    session.paint(&mut canvas, theme, scale, &input, &[], strip, |ui| {
                        view::bar(ui, &data, vertical, 0.0, 0.0);
                    });
                    let hits = &session.frame().hits;
                    let Some(members) = hits.iter().rev().find_map(|h| match &h.action {
                        Some(Msg::Edit(EditMsg::SelectGroup(m))) => Some(m.clone()),
                        _ => None,
                    }) else {
                        break;
                    };
                    let along = |r: Rect| if vertical { (r.y - strip.y, r.h) } else { (r.x - strip.x, r.w) };
                    let (a, b) = hits.iter().fold((f32::MAX, f32::MIN), |(a, b), h| match &h.action {
                        Some(Msg::Edit(EditMsg::Select(id))) if members.contains(id) => {
                            let (x, len) = along(h.rect);
                            (a.min(x), b.max(x + len))
                        }
                        _ => (a, b),
                    });
                    match show {
                        Show::Hover => {
                            let mid = (a + b) / 2.0;
                            let point = if vertical {
                                Point::new(strip.x + 3.0, strip.y + mid)
                            } else {
                                Point::new(strip.x + mid, strip.y + 3.0)
                            };
                            input = Input::at(point);
                            let _ = session.step(&input);
                        }
                        Show::Drag(to) => {
                            if let Some(edit) = data.edit.as_mut() {
                                edit.group = true;
                                edit.grab = ((b - a) / 2.0, b - a);
                                edit.drag = Some((members[0].clone(), to * LONG));
                            }
                        }
                    }
                }
            }
        }
        canvas.error.map_or(Ok(()), Err)
    })
    .map_err(|e| e.to_string())?;
    std::fs::write(path, bytes).map_err(|e| e.to_string())
}
