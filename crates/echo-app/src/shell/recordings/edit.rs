//! Inline title and speaker editing.

use echo_core::textbox::TextBox;
use echo_ui::{Rect, Ui};

use super::RecordingsPage;

#[derive(Clone, PartialEq, Eq)]
pub(super) enum EditTarget {
    Title,
    /// Track id and the turn whose name is being edited.
    Speaker(String, usize),
}

pub(super) struct InlineEdit {
    pub(super) rec_id: String,
    pub(super) target: EditTarget,
    pub(super) original: String,
    pub(super) box_: TextBox,
    pub(super) had_focus: bool,
    pub(super) just_opened: bool,
}

/// The field was left: by Enter, or by moving elsewhere. Esc drops the edit without this.
pub(super) struct EditOutcome {
    pub(super) explicit: bool,
}

impl RecordingsPage {
    pub(super) fn finish_edit(&mut self, outcome: EditOutcome) {
        let Some(edit) = self.editing.take() else { return };
        let EditOutcome { explicit } = outcome;
        let trimmed = edit.box_.text().trim().to_string();
        if trimmed == edit.original || (!explicit && trimmed.is_empty()) {
            return;
        }
        let res = match &edit.target {
            EditTarget::Title => self.backend.rename(&edit.rec_id, &trimmed),
            EditTarget::Speaker(track, _) => self.backend.rename_speaker(&edit.rec_id, track, &trimmed),
        };
        match res {
            Ok(()) => {
                self.note("");
                self.reload();
            }
            Err(e) => {
                self.fail(e);
                if explicit {
                    self.editing = Some(edit);
                }
            }
        }
    }
}

pub(super) fn paint_inline_field<A: Clone>(
    ui: &mut Ui<'_, A>,
    rect: Rect,
    name: &str,
    edit: &mut InlineEdit,
) -> Option<EditOutcome> {
    // The chat's theme has no field chrome of its own.
    let k = crate::shell::settings_look::Look::of(ui.theme());
    ui.fill(rect, 6.0, k.input);
    ui.stroke(rect, 6.0, 1.0, k.accent);
    let r = ui.text_field_at(rect, name, &mut edit.box_, name);
    if edit.just_opened {
        if let Some(id) = r.response.id {
            ui.request_focus(id);
        }
        edit.just_opened = false;
    }
    if r.response.focused {
        edit.had_focus = true;
    }
    if let Some(text) = r.copied.filter(|_| std::env::var_os("ECHO_TEST").is_none()) {
        let _ = echo_platform::screen::set_clipboard_text(&text);
    }
    if r.submitted {
        Some(EditOutcome { explicit: true })
    } else if edit.had_focus && !r.response.focused {
        Some(EditOutcome { explicit: false })
    } else {
        None
    }
}
