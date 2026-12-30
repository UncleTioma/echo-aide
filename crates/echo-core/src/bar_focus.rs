//! What keeps the bar shown and when its popups close as the focus moves (parity with Echo 0.50).

/// Everything that keeps an auto-hiding bar on screen.
#[derive(Clone, Copy, Debug, Default)]
pub struct Raise {
    /// The pill's text field has the keyboard, or the pill shows something of its own.
    pub pill_input: bool,
    pub voice: bool,
    /// The chat window is in front.
    pub assistant: bool,
    /// A popup, menu or the widget gallery is open.
    pub popup: bool,
    /// The pointer came to the screen edge or is over the bar.
    pub pointer: bool,
    /// A button is held on the bar (a drag).
    pub pressed: bool,
    /// A tray program's own menu is up.
    pub menu: bool,
    /// The desktop is in front (Win+D).
    pub desktop: bool,
}

impl Raise {
    pub fn any(&self) -> bool {
        self.pill_input
            || self.voice
            || self.assistant
            || self.popup
            || self.pointer
            || self.pressed
            || self.menu
            || self.desktop
    }
}

/// Which window has the focus after a change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Front {
    /// None for a moment, one of the bar's own windows, or the language picker of Win+Space.
    Ours,
    /// The window the bar itself handed the keyboard back to.
    Returned,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FocusLoss {
    /// A button went down outside both the bar and the popup.
    OutsideClick,
    Front(Front),
}

/// Reasons a popup stays although the focus left it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Hold {
    /// A file dialog, an unsaved form or a running test belongs to the popup.
    pub work: bool,
    /// A tray program's own menu was opened from the popup and owns the focus now.
    pub tray_menu: bool,
}

pub fn popup_closes(loss: FocusLoss, hold: Hold) -> bool {
    if hold.work {
        return false;
    }
    match loss {
        FocusLoss::OutsideClick => true,
        FocusLoss::Front(front) => front == Front::Other && !hold.tray_menu,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reason_alone_keeps_the_bar() {
        let idle = Raise::default();
        assert!(!idle.any());
        for raise in [
            Raise { pill_input: true, ..idle },
            Raise { voice: true, ..idle },
            Raise { assistant: true, ..idle },
            Raise { popup: true, ..idle },
            Raise { pointer: true, ..idle },
            Raise { pressed: true, ..idle },
            Raise { menu: true, ..idle },
            Raise { desktop: true, ..idle },
        ] {
            assert!(raise.any(), "{raise:?}");
        }
    }

    #[test]
    fn popups_close_when_the_focus_goes_elsewhere() {
        let free = Hold::default();
        assert!(popup_closes(FocusLoss::OutsideClick, free));
        assert!(popup_closes(FocusLoss::Front(Front::Other), free));
        assert!(!popup_closes(FocusLoss::Front(Front::Ours), free));
        assert!(!popup_closes(FocusLoss::Front(Front::Returned), free));
    }

    #[test]
    fn a_file_dialog_or_a_tray_menu_keeps_the_popup() {
        let work = Hold { work: true, ..Hold::default() };
        assert!(!popup_closes(FocusLoss::OutsideClick, work));
        assert!(!popup_closes(FocusLoss::Front(Front::Other), work));
        let tray = Hold { tray_menu: true, ..Hold::default() };
        assert!(!popup_closes(FocusLoss::Front(Front::Other), tray));
        assert!(popup_closes(FocusLoss::OutsideClick, tray));
    }
}
