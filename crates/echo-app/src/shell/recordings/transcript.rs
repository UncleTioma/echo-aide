//! The transcript as turns. Lines are wrapped only when the text or the width changes, and only
//! the turns in view are painted.

use echo_core::{
    chat::feed::wrap_plain,
    recordings::{clock_text, merge_turns, DraftSegment},
};
use echo_ui::{Rect, Role, Spec, TextStyle, Ui};

use super::edit::{paint_inline_field, EditOutcome, EditTarget, InlineEdit};
use super::frame::{speaker_color, speaker_name};
use super::Do;
use crate::shell::settings_look::{mono_of, put, ring, style, style_of, Look};

const NAME_H: f32 = 18.0;
const LINE_H: f32 = 22.0;
const TURN_GAP: f32 = 14.0;
/// The timestamp column; narrow views put the time beside the name.
const TIME_W: f32 = 76.0;
const NARROW: f32 = 360.0;
const TEXT: TextStyle = style_of(14.0);

struct Placed {
    y: f32,
    lines: Vec<String>,
}

#[derive(Default)]
pub(super) struct Transcript {
    turns: Vec<DraftSegment>,
    placed: Vec<Placed>,
    width: f32,
    height: f32,
    /// How many times the text was wrapped, for tests.
    pub layouts: usize,
}

fn height_of(lines: usize) -> f32 {
    NAME_H + 2.0 + lines.max(1) as f32 * LINE_H
}

impl Transcript {
    pub fn set(&mut self, segments: &[DraftSegment]) {
        self.turns = merge_turns(segments);
        self.width = 0.0;
    }

    pub fn forget_layout(&mut self) {
        self.width = 0.0;
    }

    pub fn is_empty(&self) -> bool {
        self.turns.is_empty()
    }

    pub fn layout<A: Clone>(&mut self, ui: &mut Ui<'_, A>, width: f32) -> f32 {
        if width != self.width {
            self.width = width;
            self.layouts += 1;
            let text_w = if width < NARROW { width } else { width - TIME_W };
            let mut y = 0.0;
            self.placed = self
                .turns
                .iter()
                .map(|turn| {
                    let lines = wrap_plain(&turn.text, text_w.max(60.0), |s| ui.measure(s, &TEXT).x);
                    let placed = Placed { y, lines };
                    y += height_of(placed.lines.len()) + TURN_GAP;
                    placed
                })
                .collect();
            self.height = (y - TURN_GAP).max(0.0);
        }
        self.height
    }

    /// Paints the turns that cross `view`; `area` is the whole text, already scrolled.
    #[allow(clippy::too_many_arguments)]
    pub fn paint<A: Clone>(
        &self,
        ui: &mut Ui<'_, A>,
        k: &Look,
        area: Rect,
        view: Rect,
        speakers: &[echo_core::recordings::Speaker],
        mut editing: Option<&mut InlineEdit>,
        noop: &A,
        actions: &mut Vec<Do>,
    ) -> Option<EditOutcome> {
        let narrow = self.width < NARROW;
        let top = view.y - area.y;
        let first = self.placed.partition_point(|p| p.y + height_of(p.lines.len()) < top);
        let mut outcome = None;
        for (i, (turn, placed)) in self.turns.iter().zip(&self.placed).enumerate().skip(first) {
            let y = area.y + placed.y;
            if y > view.bottom() {
                break;
            }
            let time = clock_text(turn.start_ms);
            let time_style = mono_of(12.0);
            let text_x = if narrow { area.x } else { area.x + TIME_W };
            let mut name_x = text_x;
            put(ui, &time, Rect::new(area.x, y + 1.0, TIME_W - 8.0, 16.0), time_style, k.ink5);
            if narrow {
                name_x += ui.measure(&time, &time_style).x.ceil() + 10.0;
            }
            let name = speaker_name(speakers, &turn.track);
            let color = speaker_color(k, &turn.track);
            let edit = editing
                .as_deref_mut()
                .filter(|e| matches!(&e.target, EditTarget::Speaker(t, n) if *t == turn.track && *n == i));
            ui.push_id(&i);
            if let Some(edit) = edit {
                let field = Rect::new(name_x - 4.0, y - 3.0, 200.0f32.min(area.right() - name_x), 24.0);
                outcome = paint_inline_field(ui, field, echo_core::i18n::tr("Speaker name"), edit);
            } else {
                let st = style(12.0, 600);
                let w = (ui.measure(&name, &st).x.ceil() + 2.0).min(area.right() - name_x);
                let rect = Rect::new(name_x, y, w, NAME_H);
                let id = ui.make_id("speaker");
                let label = echo_core::i18n::tr("Rename speaker");
                let mut spec = Spec::clickable(Role::Button, label, noop.clone());
                spec.value = Some(name.clone());
                let known = speakers.iter().any(|s| s.id == turn.track);
                let r = ui.widget(id, rect, spec);
                put(ui, &name, Rect::new(name_x, y, w, 16.0), st, color);
                if r.hovered && known {
                    ui.fill(Rect::new(name_x, y + 16.0, w - 2.0, 1.0), 0.0, color);
                }
                ring(ui, &r, 4.0);
                if r.clicked && known {
                    actions.push(Do::EditSpeaker(turn.track.clone(), i));
                }
            }
            ui.pop_id();
            for (n, line) in placed.lines.iter().enumerate() {
                let line_y = y + NAME_H + 2.0 + n as f32 * LINE_H;
                if line_y + LINE_H >= view.y && line_y <= view.bottom() {
                    put(ui, line, Rect::new(text_x, line_y, area.right() - text_x, LINE_H), TEXT, k.ink2);
                }
            }
        }
        outcome
    }
}
