//! Hiding the chat when another program comes in front. A child of `window`, as `panel_actions` is.

use super::*;
use echo_core::blur_hide::{Front, Now};
use echo_platform::windows::info;

impl Chat {
    /// Looks at who has the focus and hides the chat when it was lost. `allowed`: the bar is there
    /// to bring it back.
    pub fn follow_focus(&mut self, allowed: bool) {
        if !self.visible {
            return;
        }
        let id = info::foreground();
        let front = if id == self.hwnd.0 as usize as u64 {
            Front::Here
        } else if id == 0 || info::window_pid(id) == std::process::id() || info::is_language_picker(id) {
            Front::Ours
        } else {
            Front::Other
        };
        // SAFETY: reads our own window's minimized state.
        let minimized = unsafe { IsIconic(self.hwnd).as_bool() };
        let now = Now { allowed, front, minimized, held: self.is_held() };
        if self.blur.step(now, self.started.elapsed()) {
            self.hide_unfocused();
        }
    }

    /// Something of the chat's own is unfinished: hiding would take it away.
    pub(super) fn is_held(&self) -> bool {
        let v = &self.view;
        echo_platform::save_dialog::any_open()
            || self.capturing.is_some()
            || self.screen_job.is_some()
            || v.dragging_files
            || v.confirm_delete.is_some()
            || v.settings.as_ref().is_some_and(|p| p.is_asking())
            || v.recordings_page.as_ref().is_some_and(|p| p.is_asking())
            || v.quick.as_ref().is_some_and(AliasesPanel::is_busy)
    }

    /// As `hide`, but the open panel is there when the chat comes back: the user only looked away.
    pub(super) fn hide_unfocused(&mut self) {
        if let Some(page) = &mut self.view.settings {
            Page::blur(page.as_mut());
            CAPTURING.set(false);
            echo_platform::keys::suspend(false);
        }
        if let Some(page) = &mut self.view.recordings_page {
            page.close();
        }
        let v = &mut self.view;
        let open = (v.settings.take(), v.recordings_page.take(), v.side);
        self.hide();
        let v = &mut self.view;
        (v.settings, v.recordings_page, v.side) = open;
    }

    /// What a new chat window could not bring back; the draft it can.
    pub(super) fn has_leftovers(&self) -> bool {
        let v = &self.view;
        !self.attachments.is_empty()
            || !v.feed.following()
            || v.settings.is_some()
            || v.recordings_page.is_some()
            || v.side.is_some()
    }
}
