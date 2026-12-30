use crate::canvas::Canvas;
use crate::geom::Point;
use crate::markdown::layout::{DrawCmd, MarkdownHit};
use crate::record::{Cursor, Role};
use crate::ui::{Spec, Ui};
use echo_core::i18n::tr;

pub(crate) fn paint_cmds(cmds: &[DrawCmd], origin: Point, canvas: &mut dyn Canvas) {
    let (dx, dy) = (origin.x, origin.y);
    for cmd in cmds {
        match cmd {
            DrawCmd::FillRRect { rect, radius, color } => {
                canvas.fill_rrect(rect.translate(dx, dy), *radius, *color);
            }
            DrawCmd::StrokeRRect { rect, radius, width, color } => {
                canvas.stroke_rrect(rect.translate(dx, dy), *radius, *width, *color);
            }
            DrawCmd::Text { text, rect, style, color, opts } => {
                canvas.text(text, rect.translate(dx, dy), style, *color, *opts);
            }
            DrawCmd::Glyph { glyph, rect, size, color } => {
                canvas.glyph(*glyph, rect.translate(dx, dy), *size, *color);
            }
            DrawCmd::Line { a, b, width, color } => {
                canvas.line(Point::new(a.x + dx, a.y + dy), Point::new(b.x + dx, b.y + dy), *width, *color);
            }
            DrawCmd::Math { text, origin, size, y_scale, color } => {
                canvas.math_text(text, Point::new(origin.x + dx, origin.y + dy), *size, *y_scale, *color);
            }
            DrawCmd::PushClip { rect, radius } => {
                canvas.push_clip(rect.translate(dx, dy), *radius);
            }
            DrawCmd::PopClip => {
                canvas.pop_clip();
            }
        }
    }
}

pub(crate) fn record_ui_hits<A: Clone>(
    hits: &[MarkdownHit],
    origin: Point,
    ui: &mut Ui<'_, A>,
    on_action: &mut impl FnMut(&MarkdownHit) -> Option<A>,
) {
    for hit in hits {
        let translated = hit.translated(origin);
        match &translated {
            MarkdownHit::Link { rect, url, label } => {
                let id = ui.make_id(&("md-link", url.as_str()));
                let mut spec = Spec::new(Role::Button, label.as_str());
                spec.action = on_action(&translated);
                spec.focusable = spec.action.is_some();
                spec.cursor = Cursor::Hand;
                spec.value = Some(url.clone());
                spec.tooltip = Some(url.clone());
                let resp = ui.widget(id, *rect, spec);
                ui.focus_ring(&resp, 3.0);
            }
            MarkdownHit::CopyCode { rect, code, lang } => {
                let id = ui.make_id(&("md-copy", lang.as_str(), code.as_str()));
                let mut spec = Spec::new(Role::Button, tr("Copy"));
                spec.action = on_action(&translated);
                spec.focusable = spec.action.is_some();
                spec.cursor = Cursor::Hand;
                spec.tooltip = Some(tr("Copy").to_string());
                let resp = ui.widget(id, *rect, spec);
                if resp.hovered && resp.enabled {
                    let c = ui.theme().hover;
                    ui.fill(*rect, 4.0, c);
                }
                ui.focus_ring(&resp, 4.0);
            }
            MarkdownHit::Image { rect, alt, url } => {
                let label = if alt.is_empty() { "[image]" } else { alt.as_str() };
                let id = ui.make_id(&("md-img", url.as_str(), label));
                if let Some(action) = on_action(&translated) {
                    let spec = Spec {
                        action: Some(action),
                        focusable: true,
                        cursor: Cursor::Hand,
                        value: Some(url.clone()),
                        ..Spec::new(Role::Image, label)
                    };
                    let resp = ui.widget(id, *rect, spec);
                    ui.focus_ring(&resp, 4.0);
                } else {
                    ui.a11y_text(id, Role::Image, label, *rect);
                }
            }
        }
    }
}
