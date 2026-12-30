//! The recorder's spinner on the bar and its popup: it turns while a recording is transcribed and
//! can be seen, and asks for frames only then.

use std::time::Duration;

/// As often as the chat's model menu.
pub const FRAME: Duration = Duration::from_millis(33);

#[derive(Debug, Default)]
pub struct Spinner {
    /// Degrees; stands still at the start when animations are off.
    pub angle: f32,
    drawn: Duration,
}

impl Spinner {
    /// Turns the spinner if its next frame is due; true when it is to be drawn again.
    pub fn step(&mut self, now: Duration, turning: bool) -> bool {
        if !turning || now.saturating_sub(self.drawn) < FRAME {
            return false;
        }
        self.drawn = now;
        self.angle = super::chat::models::spin_at(now.as_millis() as u64);
        true
    }

    /// How long until the next frame, while it is turning.
    pub fn wait(&self, now: Duration) -> Duration {
        (self.drawn + FRAME).saturating_sub(now).max(Duration::from_millis(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_turns_once_a_frame_and_only_while_wanted() {
        let mut s = Spinner::default();
        let ms = Duration::from_millis;
        assert!(!s.step(ms(5000), false));
        assert_eq!(s.angle, 0.0);
        assert!(s.step(ms(5250), true));
        assert_eq!((s.angle, s.wait(ms(5250))), (90.0, FRAME));
        assert!(!s.step(ms(5260), true), "other events do not make it faster");
        assert_eq!(s.wait(ms(5260)), ms(23));
        assert!(s.step(ms(5283), true));
    }

    #[test]
    fn a_turn_repaints_only_the_chip() {
        use crate::shell::damage::{damage, Damage};
        use crate::shell::view::{self, Msg, PanelKind};
        let mut data = crate::shell::render::sample_data();
        crate::shell::actions_view::sample(&mut data);
        data.actions.recorder = echo_core::bar_actions::RecorderChip::Transcribing { percent: 40 };
        for id in ["clipboard", "shelf", "recorder"] {
            data.layout.entries.push(echo_core::settings::BarEntry {
                id: id.into(),
                r#type: "widget".into(),
                ..Default::default()
            });
        }
        let mut bar = |angle: f32| {
            data.actions.spinner.angle = angle;
            let (mut canvas, mut session) = (echo_ui::RecordingCanvas::new(), echo_ui::Session::<Msg>::new());
            let (theme, r) = (echo_ui::Theme::dark(), echo_ui::Rect::new(0.0, 0.0, 1600.0, 64.0));
            session.paint(&mut canvas, &theme, 1.0, &Default::default(), &[], r, |ui| {
                view::bar(ui, &data, false, 0.0, 0.0);
            });
            (session.frame().clone(), canvas.ops)
        };
        let (frame, before) = bar(0.0);
        let chip = frame.hits.iter().find(|h| h.action == Some(Msg::Open(PanelKind::Recorder))).expect("the chip").rect;
        let Damage::Area(a) = damage(&before, &bar(120.0).1) else { panic!("one area") };
        assert!(a.w <= 20.0 && a.x >= chip.x - 1.0 && a.right() <= chip.right() + 1.0, "{a:?} {chip:?}");
    }
}
