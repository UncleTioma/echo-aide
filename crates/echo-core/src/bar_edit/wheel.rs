//! Wheel and touchpad deltas into screen switches: one swipe is one switch, although a
//! touchpad keeps sending a decaying tail after the finger lifts.

const MIN_DELTA: f32 = 4.0;
/// No events for this long ends the gesture, ms.
const PAUSE_MS: u64 = 90;
/// After a switch only a reversal or a pause may switch again for this long, ms.
const LOCK_MS: u64 = 160;
const PUSH_FLOOR: f32 = 18.0;
const DECAY_ARM: f32 = 0.6;
const PUSH_RATIO: f32 = 1.6;

#[derive(Debug, Default)]
pub struct WheelGesture {
    last: Option<(u64, i8)>,
    switched: Option<u64>,
    valley: f32,
    peak: f32,
    armed: bool,
}

impl WheelGesture {
    /// `delta` in CSS pixels, positive towards the next screen. Returns the switch, if any.
    pub fn feed(&mut self, delta: f32, now: u64) -> i8 {
        let (abs, dir) = (delta.abs(), if delta > 0.0 { 1 } else { -1 });
        let paused = self.last.is_none_or(|(t, _)| now.saturating_sub(t) > PAUSE_MS);
        let reversed = self.last.is_none_or(|(_, d)| d != dir);
        self.last = Some((now, dir));
        if paused {
            (self.switched, self.valley, self.peak, self.armed) = (None, f32::MAX, 0.0, false);
        }
        if self.switched.is_some() {
            // The swipe's own ramp-up must not look like a new push.
            self.peak = self.peak.max(abs);
            if !self.armed && abs < self.peak * DECAY_ARM {
                (self.armed, self.valley) = (true, abs);
            }
            if self.armed {
                self.valley = self.valley.min(abs);
            }
        }
        if abs < MIN_DELTA {
            return 0;
        }
        let go = self.switched.is_none_or(|at| {
            let pushed = self.armed && abs >= PUSH_FLOOR && abs > self.valley * PUSH_RATIO + 6.0;
            now.saturating_sub(at) > LOCK_MS && (reversed || pushed)
        });
        if !go {
            return 0;
        }
        (self.switched, self.valley, self.peak, self.armed) = (Some(now), f32::MAX, abs, false);
        dir
    }
}

/// The screen `dir` steps from `page`; the ends do not wrap.
pub fn turn(page: usize, dir: i8, pages: usize) -> usize {
    page.saturating_add_signed(isize::from(dir)).min(pages.saturating_sub(1))
}
