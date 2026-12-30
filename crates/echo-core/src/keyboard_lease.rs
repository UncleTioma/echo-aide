//! The bar borrows the keyboard while something in it is typed into, and gives it back to the
//! window that had it. Pure: the platform reports windows as numbers (0 = none).

#[derive(Clone, Copy, Debug, Default)]
pub struct Lease {
    held: bool,
    /// Windows refused to give us the foreground; no retry until the wish is dropped.
    refused: bool,
    /// The last window in front that was not ours: who gets the keyboard back.
    owner: isize,
    /// Given back to, until the focus moves on from there.
    returned: isize,
}

impl Lease {
    pub fn held(&self) -> bool {
        self.held
    }

    pub fn refused(&self) -> bool {
        self.refused
    }

    /// The keyboard is about to be taken while `front` has it.
    pub fn take(&mut self, front: isize, ours: bool) {
        self.held = true;
        self.returned = 0;
        // Already on one of our windows: the owner from before it still stands.
        if !ours {
            self.owner = front;
        }
    }

    /// The take did not work.
    pub fn refuse(&mut self) {
        self.held = false;
        self.refused = true;
    }

    /// The focus changed, or the user clicked a window that will take it.
    pub fn front(&mut self, window: isize, ours: bool) {
        if window != 0 && !ours {
            if self.held {
                self.owner = window;
            }
            if window != self.returned {
                self.returned = 0;
            }
        }
    }

    /// Nothing is typed into any more. `still_ours` is whether our window has the keyboard now;
    /// the answer is the window to bring to the front.
    pub fn release(&mut self, still_ours: bool) -> Option<isize> {
        self.refused = false;
        if !std::mem::take(&mut self.held) || !still_ours || self.owner == 0 {
            return None;
        }
        self.returned = self.owner;
        Some(self.owner)
    }

    /// Whether `front` is the window the keyboard was just handed to: not the user looking away.
    pub fn returned_to(&self, front: isize) -> bool {
        front != 0 && self.returned == front
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_ends_and_the_previous_window_gets_the_keyboard() {
        let mut l = Lease::default();
        l.take(7, false);
        assert_eq!(l.release(true), Some(7));
        assert!(l.returned_to(7));
        l.front(9, false);
        assert!(!l.returned_to(7));
        assert_eq!(l.release(true), None, "nothing is held any more");
    }

    #[test]
    fn a_user_who_already_left_is_not_pulled_back() {
        let mut l = Lease::default();
        l.take(7, false);
        l.front(9, false);
        assert_eq!(l.release(false), None);
    }

    #[test]
    fn coming_back_to_the_bar_returns_to_the_latest_window() {
        let mut l = Lease::default();
        l.take(7, false);
        // Alt+Tab to 9, then a click on the bar again.
        l.front(9, false);
        l.front(1, true);
        l.front(0, false);
        assert_eq!(l.release(true), Some(9));
    }

    #[test]
    fn a_click_outside_decides_where_the_keyboard_goes() {
        let mut l = Lease::default();
        l.take(7, false);
        // The click is seen before the window is activated: giving 7 the focus would undo it.
        l.front(9, false);
        assert_eq!(l.release(true), Some(9));
    }

    #[test]
    fn taking_from_our_own_window_keeps_the_owner() {
        let mut l = Lease::default();
        l.take(7, false);
        l.release(true);
        l.take(1, true);
        assert_eq!(l.release(true), Some(7));
        l.take(0, false);
        assert_eq!(l.release(true), None, "nobody had it");
    }

    #[test]
    fn a_refusal_holds_nothing_and_is_retried_only_after_release() {
        let mut l = Lease::default();
        l.take(7, false);
        l.refuse();
        assert!(l.refused() && !l.held());
        assert_eq!(l.release(false), None);
        assert!(!l.refused());
    }
}
