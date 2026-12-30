//! Topics: one bit per kind of state change. A surface repaints only if it cares about a changed bit.

use std::ops::{BitOr, BitOrAssign};

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug, Default)]
pub struct Topics(pub u64);

impl Topics {
    pub const NONE: Topics = Topics(0);
    pub const ALL: Topics = Topics(u64::MAX);
    /// Hover, press, focus changes: reserved so every surface can opt into pointer feedback.
    pub const INPUT: Topics = Topics(1 << 63);

    /// `n` in 0..63 (bit 63 is `INPUT`).
    pub const fn bit(n: u32) -> Topics {
        assert!(n < 63, "topic bit out of range");
        Topics(1 << n)
    }
    pub fn is_empty(self) -> bool {
        self.0 == 0
    }
    pub fn intersects(self, o: Topics) -> bool {
        self.0 & o.0 != 0
    }
    pub fn contains(self, o: Topics) -> bool {
        self.0 & o.0 == o.0
    }
}

impl BitOr for Topics {
    type Output = Topics;
    fn bitor(self, o: Topics) -> Topics {
        Topics(self.0 | o.0)
    }
}

impl BitOrAssign for Topics {
    fn bitor_assign(&mut self, o: Topics) {
        self.0 |= o.0;
    }
}

/// A surface repaints iff it cares about at least one changed topic.
pub fn needs_repaint(surface: Topics, changed: Topics) -> bool {
    surface.intersects(changed)
}

/// Collects changed topics between ticks and repaints only the interested surfaces.
pub struct Scheduler<S> {
    surfaces: Vec<(S, Topics)>,
    pending: Topics,
}

impl<S> Default for Scheduler<S> {
    fn default() -> Self {
        Scheduler { surfaces: Vec::new(), pending: Topics::NONE }
    }
}

impl<S> Scheduler<S> {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn register(&mut self, surface: S, cares_about: Topics) {
        self.surfaces.push((surface, cares_about));
    }
    pub fn mark(&mut self, changed: Topics) {
        self.pending |= changed;
    }
    pub fn pending(&self) -> Topics {
        self.pending
    }
    /// Calls `repaint` for each surface that cares about a pending topic; returns the number of calls.
    /// With nothing pending it does nothing at all.
    pub fn flush(&mut self, mut repaint: impl FnMut(&S)) -> usize {
        if self.pending.is_empty() {
            return 0;
        }
        let changed = std::mem::take(&mut self.pending);
        let mut n = 0;
        for (s, topics) in &self.surfaces {
            if needs_repaint(*topics, changed) {
                repaint(s);
                n += 1;
            }
        }
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLOCK: Topics = Topics::bit(0);
    const VOLUME: Topics = Topics::bit(1);
    const CHAT: Topics = Topics::bit(2);

    #[test]
    fn bits_combine_and_intersect() {
        let t = CLOCK | VOLUME;
        assert!(t.contains(CLOCK) && t.contains(VOLUME) && !t.contains(CHAT));
        assert!(t.intersects(VOLUME | CHAT));
        assert!(!t.intersects(CHAT));
        assert!(Topics::NONE.is_empty());
    }

    #[test]
    fn needs_repaint_only_on_overlap() {
        assert!(needs_repaint(CLOCK | CHAT, CHAT));
        assert!(!needs_repaint(CLOCK, VOLUME));
        assert!(!needs_repaint(CLOCK, Topics::NONE));
    }

    #[test]
    fn tick_without_changes_makes_zero_repaint_calls() {
        let mut s = Scheduler::new();
        s.register("bar", CLOCK | VOLUME | Topics::INPUT);
        s.register("chat", CHAT | Topics::INPUT);
        let mut calls = 0;
        for _ in 0..100 {
            s.flush(|_| calls += 1);
        }
        assert_eq!(calls, 0);
    }

    #[test]
    fn only_interested_surfaces_repaint_and_pending_clears() {
        let mut s = Scheduler::new();
        s.register("bar", CLOCK | VOLUME);
        s.register("chat", CHAT);
        s.mark(VOLUME);
        let mut painted = Vec::new();
        assert_eq!(s.flush(|n| painted.push(*n)), 1);
        assert_eq!(painted, ["bar"]);
        assert_eq!(s.flush(|n| painted.push(*n)), 0);
        s.mark(CLOCK);
        s.mark(CHAT);
        assert_eq!(s.flush(|n| painted.push(*n)), 2);
    }
}
