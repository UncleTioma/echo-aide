//! The short answer panel: what it shows, how tall it wants to be, when it goes away.

use std::time::Duration;

pub const PAD: f32 = 14.0;
pub const HEADER_H: f32 = 40.0;
pub const MIN_H: f32 = 96.0;
pub const MAX_H: f32 = 360.0;

const COLLAPSE_BASE: Duration = Duration::from_secs(8);
const COLLAPSE_MAX: Duration = Duration::from_secs(40);
/// Extra reading time, per character of the answer.
const PER_CHAR: Duration = Duration::from_millis(40);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Streaming,
    Done,
    Failed,
}

/// How long a finished answer of `chars` characters stays.
pub fn collapse_delay(chars: usize) -> Duration {
    COLLAPSE_BASE.saturating_add(PER_CHAR.saturating_mul(u32::try_from(chars).unwrap_or(u32::MAX))).min(COLLAPSE_MAX)
}

/// A code block cut off mid-way must not swallow what follows.
fn close_fence(text: &mut String) {
    if text.lines().filter(|l| l.trim_start().starts_with("```")).count() % 2 == 1 {
        text.push_str("\n```");
    }
}

#[derive(Clone, Debug)]
pub struct Answer {
    pub prompt: String,
    /// The router's remark about this answer, shown under the text.
    pub notice: String,
    text: String,
    /// Bytes of `text` that stay when the provider changes, and where the last note starts.
    kept: usize,
    note_at: usize,
    status: Status,
    /// Target height; it never shrinks while the panel is open.
    height: f32,
    content_h: f32,
    scroll: f32,
    /// The view follows the end of the text until the user scrolls away.
    follow: bool,
    hovered: bool,
    collapse_at: Option<Duration>,
}

impl Answer {
    pub fn new(prompt: impl Into<String>) -> Self {
        Self {
            prompt: prompt.into(),
            notice: String::new(),
            text: String::new(),
            kept: 0,
            note_at: 0,
            status: Status::Streaming,
            height: MIN_H,
            content_h: 0.0,
            scroll: 0.0,
            follow: true,
            hovered: false,
            collapse_at: None,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn status(&self) -> Status {
        self.status
    }

    pub fn height(&self) -> f32 {
        self.height
    }

    pub fn scroll(&self) -> f32 {
        self.scroll
    }

    pub fn viewport_h(&self) -> f32 {
        self.height - HEADER_H - PAD
    }

    pub fn push(&mut self, delta: &str) {
        if self.status == Status::Streaming {
            self.text.push_str(delta);
        }
    }

    /// Drops what the current provider streamed; earlier providers' text stays.
    pub fn clear_streamed(&mut self) {
        if self.status == Status::Streaming {
            self.text.truncate(self.kept);
        }
    }

    /// Another provider goes on: keep what arrived and put `note` under it.
    pub fn switch(&mut self, note: &str) {
        if self.status != Status::Streaming {
            return;
        }
        if self.kept > 0 && self.text.len() == self.kept {
            // The one before said nothing: its note goes.
            self.text.truncate(self.note_at);
        }
        close_fence(&mut self.text);
        self.note_at = self.text.len();
        self.text.push_str("\n\n");
        self.text.push_str(note);
        self.text.push_str("\n\n");
        self.kept = self.text.len();
    }

    /// The final text replaces what the current provider streamed (the router may have
    /// rewritten it).
    pub fn finish(&mut self, text: String, now: Duration) {
        let full = format!("{}{text}", &self.text[..self.kept]);
        self.end(Status::Done, full, now);
    }

    /// What already arrived stays; the message goes under it.
    pub fn fail(&mut self, message: String, now: Duration) {
        let mut full = std::mem::take(&mut self.text);
        if !full.is_empty() {
            close_fence(&mut full);
            full.truncate(full.trim_end().len());
            full.push_str("\n\n");
        }
        full.push_str(&message);
        self.end(Status::Failed, full, now);
    }

    fn end(&mut self, status: Status, text: String, now: Duration) {
        self.text = text;
        self.status = status;
        self.arm(now);
    }

    fn arm(&mut self, now: Duration) {
        self.collapse_at = (self.status != Status::Streaming && !self.hovered)
            .then(|| now + collapse_delay(self.text.chars().count()));
    }

    /// Starts the countdown anew, e.g. after the reply has been said aloud.
    pub fn restart(&mut self, now: Duration) {
        self.arm(now);
    }

    /// Takes the measured height of the text and returns the panel's target height.
    pub fn layout(&mut self, content_h: f32) -> f32 {
        self.content_h = content_h;
        let wanted = (content_h.ceil() + HEADER_H + PAD).clamp(MIN_H, MAX_H);
        self.height = self.height.max(wanted);
        let max = self.max_scroll();
        self.scroll = if self.follow { max } else { self.scroll.min(max) };
        self.height
    }

    pub fn max_scroll(&self) -> f32 {
        (self.content_h - self.viewport_h()).max(0.0)
    }

    /// `dy` is positive towards the top of the text.
    pub fn wheel(&mut self, dy: f32) {
        self.scroll = (self.scroll - dy).clamp(0.0, self.max_scroll());
        self.follow = self.scroll >= self.max_scroll() - 0.5;
    }

    /// The pointer over the panel stops the countdown; leaving restarts it in full.
    pub fn hover(&mut self, on: bool, now: Duration) {
        if on != self.hovered {
            self.hovered = on;
            self.arm(now);
        }
    }

    /// When to collapse; `None` while streaming or hovered, so nothing ticks.
    pub fn collapse_at(&self) -> Option<Duration> {
        self.collapse_at
    }

    pub fn expired(&self, now: Duration) -> bool {
        self.collapse_at.is_some_and(|at| now >= at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_motion::{Animated, Spring};

    const fn secs(s: u64) -> Duration {
        Duration::from_secs(s)
    }

    #[test]
    fn height_only_grows_and_is_bounded() {
        let mut a = Answer::new("q");
        assert_eq!(a.layout(0.0), MIN_H);
        assert_eq!(a.layout(120.0), 120.0 + HEADER_H + PAD);
        // A shorter final text must not pull the panel back.
        assert_eq!(a.layout(20.0), 120.0 + HEADER_H + PAD);
        assert_eq!(a.layout(5000.0), MAX_H);
        assert_eq!(a.scroll(), 5000.0 - (MAX_H - HEADER_H - PAD));
    }

    #[test]
    fn a_switch_keeps_the_partial_answer() {
        let mut a = Answer::new("q");
        a.push("half");
        a.switch("to B");
        a.switch("to C");
        a.push("who");
        a.clear_streamed();
        a.push("whole");
        assert_eq!(a.text(), "half\n\nto C\n\nwhole");
        a.finish("whole.".into(), secs(1));
        assert_eq!(a.text(), "half\n\nto C\n\nwhole.");
    }

    #[test]
    fn a_failure_keeps_what_arrived() {
        let mut a = Answer::new("q");
        a.push("```\ncode");
        a.fail("broke".into(), secs(1));
        assert_eq!(a.text(), "```\ncode\n```\n\nbroke");
        let mut b = Answer::new("q");
        b.fail("broke".into(), secs(1));
        assert_eq!(b.text(), "broke");
    }

    #[test]
    fn scrolling_up_stops_following_and_the_end_resumes_it() {
        let mut a = Answer::new("q");
        a.layout(1000.0);
        a.wheel(100.0);
        let held = a.scroll();
        a.layout(1100.0);
        assert_eq!(a.scroll(), held);
        a.wheel(-10_000.0);
        a.layout(1200.0);
        assert_eq!(a.scroll(), a.max_scroll());
    }

    #[test]
    fn collapses_after_reading_time_unless_streaming_or_hovered() {
        let mut a = Answer::new("q");
        a.push("Hello");
        assert_eq!(a.collapse_at(), None);
        a.finish("Hello".into(), secs(1));
        let at = secs(1) + collapse_delay(5);
        assert_eq!(a.collapse_at(), Some(at));
        a.hover(true, secs(2));
        assert!(!a.expired(secs(100)));
        a.hover(false, secs(100));
        assert!(!a.expired(secs(101)));
        assert!(a.expired(secs(100) + collapse_delay(5)));
        a.push("late");
        assert_eq!(a.text(), "Hello");
        assert_eq!(collapse_delay(1_000_000), COLLAPSE_MAX);
    }

    /// The panel is animated by `Spring::CALM` (critically damped): growing targets set in the
    /// middle of the motion must never make the height overshoot or step back.
    #[test]
    fn streamed_growth_moves_the_spring_forward_only() {
        let mut a = Answer::new("q");
        let mut spring = Animated::new(f64::from(MIN_H), Spring::CALM);
        let (mut now, mut last) = (0.0, f64::from(MIN_H));
        for step in 0..60 {
            let target = a.layout(20.0 * (step / 3) as f32);
            spring.retarget(now, f64::from(target));
            for _ in 0..4 {
                now += 0.008;
                let h = spring.value(now);
                assert!(h >= last - 1e-9 && h <= f64::from(target) + 1e-9, "step {step}: {last} -> {h}");
                last = h;
            }
        }
        assert!((spring.value(now + 5.0) - f64::from(MAX_H)).abs() < 1e-3);
    }
}
