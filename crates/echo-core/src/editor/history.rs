use crate::editor::buffer::{advance_pos, Pos};
use std::collections::VecDeque;

const MAX_UNDO: usize = 256;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum GroupKind {
    #[default]
    None,
    Insert,
    Backspace,
    Delete,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct EditDelta {
    pub start: Pos,
    pub old_text: String,
    pub new_text: String,
    pub anchor_before: Pos,
    pub head_before: Pos,
    pub anchor_after: Pos,
    pub head_after: Pos,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct History {
    undo: VecDeque<EditDelta>,
    redo: Vec<EditDelta>,
    group: GroupKind,
}

impl History {
    pub fn break_group(&mut self) {
        self.group = GroupKind::None;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn record(&mut self, delta: EditDelta, kind: GroupKind) {
        if delta.old_text == delta.new_text {
            return;
        }
        let has_newline = delta.new_text.contains('\n');
        let coalesced = if kind != GroupKind::None && self.group == kind {
            if let Some(top) = self.undo.back_mut() {
                try_coalesce(top, &delta, kind, has_newline)
            } else {
                false
            }
        } else {
            false
        };
        if !coalesced {
            if self.undo.len() == MAX_UNDO {
                self.undo.pop_front();
            }
            self.undo.push_back(delta);
        }
        self.group = if kind == GroupKind::Insert && has_newline { GroupKind::None } else { kind };
        self.redo.clear();
    }

    pub fn pop_undo(&mut self) -> Option<EditDelta> {
        self.group = GroupKind::None;
        let delta = self.undo.pop_back()?;
        self.redo.push(delta.clone());
        Some(delta)
    }

    pub fn pop_redo(&mut self) -> Option<EditDelta> {
        self.group = GroupKind::None;
        let delta = self.redo.pop()?;
        if self.undo.len() == MAX_UNDO {
            self.undo.pop_front();
        }
        self.undo.push_back(delta.clone());
        Some(delta)
    }
}

fn try_coalesce(top: &mut EditDelta, delta: &EditDelta, kind: GroupKind, has_newline: bool) -> bool {
    match kind {
        GroupKind::Insert => {
            if has_newline
                || top.new_text.ends_with('\n')
                || !delta.old_text.is_empty()
                || delta.start != advance_pos(top.start, &top.new_text)
            {
                return false;
            }
            top.new_text.push_str(&delta.new_text);
        }
        GroupKind::Backspace => {
            if !delta.new_text.is_empty() || advance_pos(delta.start, &delta.old_text) != top.start {
                return false;
            }
            top.start = delta.start;
            let mut merged = String::with_capacity(delta.old_text.len() + top.old_text.len());
            merged.push_str(&delta.old_text);
            merged.push_str(&top.old_text);
            top.old_text = merged;
        }
        GroupKind::Delete => {
            if !delta.new_text.is_empty() || delta.start != top.start {
                return false;
            }
            top.old_text.push_str(&delta.old_text);
        }
        GroupKind::None => return false,
    }
    top.anchor_after = delta.anchor_after;
    top.head_after = delta.head_after;
    true
}
