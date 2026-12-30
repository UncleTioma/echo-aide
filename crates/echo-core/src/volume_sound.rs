//! When Echo's volume sliders play a confirmation sound. Pure: inputs in, `bool` + next wake out.

use std::time::Duration;

use crate::volume_look;

/// Pause after the last key press on the volume slider before playing the sound.
pub const KEY_PAUSE: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SliderControl {
    Volume,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SliderInput {
    Drag,
    Key,
}

fn same_state(a: (f32, bool), b: (f32, bool)) -> bool {
    volume_look::percent(a.0) == volume_look::percent(b.0) && a.1 == b.1
}

/// Decides when a volume slider interaction plays a confirmation sound.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VolumeSound {
    drag_changed: bool,
    last_level: f32,
    last_muted: bool,
    key_due: Option<Duration>,
}

impl VolumeSound {
    pub fn changed(
        &mut self,
        control: SliderControl,
        input: SliderInput,
        before: Option<(f32, bool)>,
        after: Option<(f32, bool)>,
        blocked: bool,
        now: Duration,
    ) {
        if control != SliderControl::Volume {
            return;
        }
        let (Some(before), Some(after)) = (before, after) else {
            return;
        };
        match input {
            SliderInput::Drag => {
                self.key_due = None;
                if !same_state(before, after) {
                    self.drag_changed = true;
                }
                self.last_level = after.0;
                self.last_muted = after.1;
            }
            SliderInput::Key => {
                if blocked {
                    self.key_due = None;
                    return;
                }
                if !same_state(before, after) {
                    self.last_level = after.0;
                    self.last_muted = after.1;
                    self.key_due = (!volume_look::silent(after.0, after.1)).then(|| now + KEY_PAUSE);
                }
            }
        }
    }

    pub fn release(&mut self, blocked: bool) -> bool {
        let changed = std::mem::take(&mut self.drag_changed);
        changed && !blocked && !volume_look::silent(self.last_level, self.last_muted)
    }

    pub fn poll(&mut self, now: Duration, blocked: bool, current: Option<(f32, bool)>) -> bool {
        let Some(due) = self.key_due else {
            return false;
        };
        if now < due {
            return false;
        }
        self.key_due = None;
        if blocked {
            return false;
        }
        let (level, muted) = current.unwrap_or((self.last_level, self.last_muted));
        !volume_look::silent(level, muted)
    }

    pub fn next_wake(&self, now: Duration) -> Option<Duration> {
        self.key_due.map(|due| due.saturating_sub(now))
    }

    pub fn cancel_drag(&mut self) {
        self.drag_changed = false;
    }

    pub fn cancel(&mut self) {
        self.drag_changed = false;
        self.key_due = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn drag_with_three_values_and_release_plays_one_sound() {
        let mut s = VolumeSound::default();
        s.changed(SliderControl::Volume, SliderInput::Drag, Some((0.2, false)), Some((0.3, false)), false, ms(0));
        s.changed(SliderControl::Volume, SliderInput::Drag, Some((0.3, false)), Some((0.4, false)), false, ms(16));
        s.changed(SliderControl::Volume, SliderInput::Drag, Some((0.4, false)), Some((0.5, false)), false, ms(32));
        assert!(s.release(false));
        assert!(!s.release(false));
    }

    #[test]
    fn release_without_change_plays_nothing() {
        let mut s = VolumeSound::default();
        assert!(!s.release(false));
        s.changed(SliderControl::Volume, SliderInput::Drag, Some((0.5, false)), Some((0.5, false)), false, ms(0));
        assert!(!s.release(false));
    }

    #[test]
    fn ending_at_zero_plays_nothing() {
        let mut s = VolumeSound::default();
        s.changed(SliderControl::Volume, SliderInput::Drag, Some((0.5, false)), Some((0.2, false)), false, ms(0));
        s.changed(SliderControl::Volume, SliderInput::Drag, Some((0.2, false)), Some((0.0, false)), false, ms(16));
        assert!(!s.release(false));

        s.changed(SliderControl::Volume, SliderInput::Key, Some((0.01, false)), Some((0.0, false)), false, ms(100));
        assert_eq!(s.next_wake(ms(100)), None);
        assert!(!s.poll(ms(500), false, Some((0.0, false))));
    }

    #[test]
    fn brightness_slider_plays_nothing() {
        let mut s = VolumeSound::default();
        s.changed(SliderControl::Other, SliderInput::Drag, Some((0.2, false)), Some((0.8, false)), false, ms(0));
        assert!(!s.release(false));

        s.changed(SliderControl::Other, SliderInput::Key, Some((0.2, false)), Some((0.3, false)), false, ms(10));
        assert_eq!(s.next_wake(ms(10)), None);
        assert!(!s.poll(ms(400), false, Some((0.3, false))));
    }

    #[test]
    fn keys_play_once_after_the_pause() {
        let mut s = VolumeSound::default();
        s.changed(SliderControl::Volume, SliderInput::Key, Some((0.50, false)), Some((0.51, false)), false, ms(0));
        s.changed(SliderControl::Volume, SliderInput::Key, Some((0.51, false)), Some((0.52, false)), false, ms(100));
        s.changed(SliderControl::Volume, SliderInput::Key, Some((0.52, false)), Some((0.53, false)), false, ms(200));
        assert_eq!(s.next_wake(ms(200)), Some(KEY_PAUSE));
        assert!(!s.poll(ms(499), false, Some((0.53, false))));
        assert!(s.poll(ms(500), false, Some((0.53, false))));
        assert_eq!(s.next_wake(ms(500)), None);
        assert!(!s.poll(ms(600), false, Some((0.53, false))));
    }

    #[test]
    fn unmuting_by_clicking_slider_plays_once_on_release() {
        let mut s = VolumeSound::default();
        s.changed(SliderControl::Volume, SliderInput::Drag, Some((0.4, true)), Some((0.4, false)), false, ms(0));
        assert!(s.release(false));
    }

    #[test]
    fn listening_or_recording_suppresses_sound() {
        let mut s = VolumeSound::default();
        s.changed(SliderControl::Volume, SliderInput::Drag, Some((0.2, false)), Some((0.5, false)), false, ms(0));
        assert!(!s.release(true));

        s.changed(SliderControl::Volume, SliderInput::Key, Some((0.5, false)), Some((0.51, false)), false, ms(100));
        assert!(!s.poll(ms(500), true, Some((0.51, false))));
    }
}
