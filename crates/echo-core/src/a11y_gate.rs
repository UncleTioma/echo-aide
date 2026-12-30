//! When to rebuild a screen reader tree: once per change, never while things move.

#[derive(Debug, Default)]
pub struct Gate {
    stale: bool,
}

impl Gate {
    /// Something was drawn or moved.
    pub fn drawn(&mut self) {
        self.stale = true;
    }

    /// Whether to build now. A change seen while `moving` waits for the first call at rest.
    pub fn build(&mut self, moving: bool) -> bool {
        !moving && std::mem::take(&mut self.stale)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_drawn_builds_nothing() {
        assert!(!Gate::default().build(false));
    }

    #[test]
    fn a_motion_builds_once_when_it_settles() {
        let mut gate = Gate::default();
        for _ in 0..10 {
            gate.drawn();
            assert!(!gate.build(true));
        }
        // The last frame of the motion drew nothing new: the change is still pending.
        assert!(gate.build(false));
        assert!(!gate.build(false));
    }
}
