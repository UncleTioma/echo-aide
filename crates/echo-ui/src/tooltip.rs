//! Tooltip timing as a pure state machine, owned by the `Session`.
//!
//! The web bar had tooltips that stayed on screen (native-bar defect 4). Here a tooltip exists only while the
//! pointer is over its widget *in the current record*, and any press, key or wheel kills it until the pointer
//! leaves and returns.

use crate::geom::Rect;
use crate::ids::WidgetId;
use crate::input::{Button, Input};
use crate::interact::Interaction;
use crate::record::Frame;

pub const TOOLTIP_DELAY_MS: u64 = 500;
/// Windows hides a tooltip after about five seconds.
pub const TOOLTIP_MAX_MS: u64 = 5000;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
enum Phase {
    #[default]
    Idle,
    Waiting,
    Shown,
    /// Dismissed; stays hidden until the pointer moves to another widget.
    Suppressed,
}

#[derive(Debug, Default)]
pub struct Tooltip {
    phase: Phase,
    target: Option<WidgetId>,
    since: u64,
    anchor: Rect,
    text: String,
}

impl Tooltip {
    /// Advances with the widget under the pointer. Returns true when visibility changed.
    pub fn tick(&mut self, hover: Option<(WidgetId, Rect, &str)>, interrupted: bool, now: u64) -> bool {
        let was = self.phase == Phase::Shown;
        match hover {
            None => {
                self.phase = Phase::Idle;
                self.target = None;
            }
            Some((id, anchor, text)) => {
                if self.target != Some(id) {
                    self.target = Some(id);
                    self.since = now;
                    self.phase = Phase::Waiting;
                }
                self.anchor = anchor;
                if self.text != text {
                    self.text = text.to_string();
                }
                if interrupted {
                    self.phase = Phase::Suppressed;
                } else if self.phase == Phase::Waiting && now.saturating_sub(self.since) >= TOOLTIP_DELAY_MS {
                    self.phase = Phase::Shown;
                    self.since = now;
                } else if self.phase == Phase::Shown && now.saturating_sub(self.since) >= TOOLTIP_MAX_MS {
                    self.phase = Phase::Suppressed;
                }
            }
        }
        was != (self.phase == Phase::Shown)
    }

    pub(crate) fn update<A>(&mut self, frame: &Frame<A>, interaction: &Interaction, input: &Input) -> bool {
        let interrupted = Button::ALL.iter().any(|b| input.is_down(*b) || input.pressed(*b) || input.released(*b))
            || input.wheel != Default::default()
            || !input.keys.is_empty()
            || !input.text.is_empty();
        let hover = input
            .pointer
            .and(interaction.hovered())
            .and_then(|id| frame.hit(id))
            .and_then(|h| h.tooltip.as_deref().map(|t| (h.id, h.rect, t)));
        self.tick(hover, interrupted, input.time_ms)
    }

    /// Hide at once (surface closed, window deactivated, `WM_MOUSELEAVE`).
    pub fn dismiss(&mut self) {
        self.phase = Phase::Idle;
        self.target = None;
    }

    /// Anchor rect and text while the tooltip should be on screen.
    pub fn visible(&self) -> Option<(Rect, &str)> {
        (self.phase == Phase::Shown).then_some((self.anchor, self.text.as_str()))
    }

    /// When the host must call `step` again even without input; `None` = no timer needed.
    pub fn next_deadline(&self) -> Option<u64> {
        match self.phase {
            Phase::Waiting => Some(self.since + TOOLTIP_DELAY_MS),
            Phase::Shown => Some(self.since + TOOLTIP_MAX_MS),
            _ => None,
        }
    }
}
