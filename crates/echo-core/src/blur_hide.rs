//! When a window or a field closes by itself because another program came in front (Echo 0.50): the
//! chat (`useSpotlightHotkeys.ts`), the pill's field (`host_windows.go`) and Spotlight.

use std::time::Duration;

/// How long another program must stay in front: the focus often passes through on its way.
/// This is the chat's.
pub const GRACE: Duration = Duration::from_millis(150);
/// What is typed into waits longer: Win+Space moves the focus several times.
pub const TYPING_GRACE: Duration = Duration::from_millis(250);

/// What has the foreground, as the one that may close sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Front {
    /// Itself.
    Here,
    /// The language picker of Win+Space, where nothing tells when it goes: it is looked at again.
    Picker,
    /// Another window of Echo, the language picker of Win+Space, or nothing at all.
    Ours,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Now {
    /// The bar is there to bring the chat back; without it the chat is an ordinary window.
    pub allowed: bool,
    pub front: Front,
    pub minimized: bool,
    /// A file dialog, a capture, a question or a drag belongs to the chat.
    pub held: bool,
}

/// The focus since it was last shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BlurHide {
    /// Windows may refuse to activate a window: what never had the focus cannot lose it.
    had_focus: bool,
    lost_at: Option<Duration>,
    /// When the picker is to be looked at again.
    picker_at: Option<Duration>,
    grace: Duration,
}

impl Default for BlurHide {
    fn default() -> Self {
        Self::new(GRACE)
    }
}

impl BlurHide {
    pub fn new(grace: Duration) -> Self {
        Self { had_focus: false, lost_at: None, picker_at: None, grace }
    }

    /// Windows says that the focus left: it was there, even if no step saw it.
    pub fn left(&mut self) {
        self.had_focus = true;
    }

    /// True when the chat has to hide. `at` is any clock that does not go back.
    pub fn step(&mut self, now: Now, at: Duration) -> bool {
        if now.minimized {
            *self = Self::new(self.grace);
            return false;
        }
        self.had_focus |= now.front == Front::Here;
        self.picker_at = (self.had_focus && now.front == Front::Picker).then_some(at);
        if !now.allowed || !self.had_focus || now.held || now.front != Front::Other {
            self.lost_at = None;
            return false;
        }
        at.saturating_sub(*self.lost_at.get_or_insert(at)) >= self.grace
    }

    /// When to look again; everything else that matters arrives as an event.
    pub fn wait(&self, at: Duration) -> Option<Duration> {
        self.lost_at.or(self.picker_at).map(|from| (from + self.grace).saturating_sub(at))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHAT: Now = Now { allowed: true, front: Front::Here, minimized: false, held: false };
    const OTHER: Now = Now { front: Front::Other, ..CHAT };

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    #[test]
    fn hides_once_another_program_stays_in_front() {
        let mut b = BlurHide::default();
        assert!(!b.step(CHAT, ms(0)));
        assert_eq!(b.wait(ms(0)), None);
        assert!(!b.step(OTHER, ms(1000)));
        assert_eq!(b.wait(ms(1050)), Some(ms(100)));
        assert!(!b.step(OTHER, ms(1149)));
        assert!(b.step(OTHER, ms(1150)));
    }

    #[test]
    fn a_focus_that_comes_back_starts_over() {
        let mut b = BlurHide::default();
        b.step(CHAT, ms(0));
        b.step(OTHER, ms(10));
        for front in [Front::Here, Front::Ours] {
            assert!(!b.step(Now { front, ..CHAT }, ms(500)));
            assert_eq!(b.wait(ms(500)), None);
            assert!(!b.step(OTHER, ms(600)));
        }
    }

    #[test]
    fn echo_itself_or_nothing_in_front_never_hides_it() {
        let mut b = BlurHide::default();
        b.step(CHAT, ms(0));
        let ours = Now { front: Front::Ours, ..CHAT };
        assert!(!b.step(ours, ms(10)) && !b.step(ours, ms(9000)));
        // The focus then goes on to another program.
        assert!(!b.step(OTHER, ms(9000)));
        assert!(b.step(OTHER, ms(9200)));
    }

    #[test]
    fn a_dialog_or_a_question_keeps_it_until_it_is_over() {
        let mut b = BlurHide::default();
        b.step(CHAT, ms(0));
        let held = Now { held: true, ..OTHER };
        assert!(!b.step(held, ms(10)) && !b.step(held, ms(5000)));
        assert_eq!(b.wait(ms(5000)), None, "nothing ticks meanwhile");
        assert!(!b.step(OTHER, ms(5001)));
        assert!(b.step(OTHER, ms(5151)));
    }

    #[test]
    fn switching_the_input_language_keeps_the_field() {
        let mut b = BlurHide::new(TYPING_GRACE);
        let picker = Now { front: Front::Picker, ..CHAT };
        b.step(CHAT, ms(0));
        // The focus passes another window before and after the picker, however long that is up.
        assert!(!b.step(OTHER, ms(10)));
        for at in (20..3000).step_by(250) {
            assert!(!b.step(picker, ms(at)));
            assert_eq!(b.wait(ms(at)), Some(TYPING_GRACE), "no event tells that the picker is gone");
        }
        assert!(!b.step(OTHER, ms(3010)) && !b.step(OTHER, ms(3200)));
        assert!(!b.step(CHAT, ms(3240)));
        assert_eq!(b.wait(ms(3240)), None);
        // From the picker to another program for good.
        b.step(picker, ms(4000));
        assert!(!b.step(OTHER, ms(4100)) && !b.step(OTHER, ms(4349)));
        assert!(b.step(OTHER, ms(4350)));
    }

    #[test]
    fn a_focus_gone_before_anyone_looked_still_counts() {
        let mut b = BlurHide::new(TYPING_GRACE);
        b.left();
        assert!(!b.step(OTHER, ms(0)));
        assert!(b.step(OTHER, ms(250)));
    }

    #[test]
    fn a_window_that_never_had_the_focus_stays() {
        let mut b = BlurHide::default();
        assert!(!b.step(OTHER, ms(0)) && !b.step(OTHER, ms(9000)));
        assert_eq!(b.wait(ms(9000)), None);
    }

    #[test]
    fn minimizing_is_not_hiding() {
        let mut b = BlurHide::default();
        b.step(CHAT, ms(0));
        let down = Now { minimized: true, ..OTHER };
        assert!(!b.step(down, ms(10)) && !b.step(down, ms(9000)));
        // Restored behind another program: as one that was just opened.
        assert!(!b.step(OTHER, ms(9001)) && !b.step(OTHER, ms(9900)));
    }

    #[test]
    fn without_the_bar_it_is_an_ordinary_window() {
        let mut b = BlurHide::default();
        let alone = Now { allowed: false, ..OTHER };
        b.step(CHAT, ms(0));
        assert!(!b.step(alone, ms(10)) && !b.step(alone, ms(9000)));
    }
}
