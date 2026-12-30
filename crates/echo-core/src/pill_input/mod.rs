//! Text input inside the pill: draft, suggestion list and keys. No Windows.

pub mod answer;
pub mod autocomplete;
pub mod inline;
pub mod layout;

pub use autocomplete::{Item, ItemKind, Sources};

use crate::spotlight::Intent;
use crate::textbox::TextBox;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavKey {
    Up,
    Down,
    Tab,
    Enter,
    Escape,
}

/// What the user sent; the draft is already cleared.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Submit {
    pub query: String,
    pub intent: Intent,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Not ours: the text field may use the key.
    Ignored,
    Handled,
    /// The draft was rewritten; call `refresh`.
    Edited,
    Close,
    Submit(Submit),
}

#[derive(Default)]
pub struct PillInput {
    pub text: TextBox,
    open: bool,
    dismissed: bool,
    alias_menu: bool,
    items: Vec<Item>,
    selected: usize,
}

impl PillInput {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Opens with the draft that was left behind (0.48 keeps it until it is sent).
    pub fn open(&mut self) {
        self.open = true;
        self.dismissed = false;
    }

    pub fn close(&mut self) {
        self.open = false;
        self.alias_menu = false;
    }

    /// The list to draw; empty when hidden.
    pub fn list(&self) -> &[Item] {
        if self.open && !self.dismissed {
            &self.items
        } else {
            &[]
        }
    }

    pub fn selected(&self) -> usize {
        self.selected
    }

    pub fn alias_menu(&self) -> bool {
        self.alias_menu && !self.dismissed
    }

    /// Call after the user changed the draft.
    pub fn refresh(&mut self, sources: &Sources<'_>) {
        self.alias_menu = false;
        self.dismissed = false;
        self.selected = 0;
        self.items = autocomplete::suggest(self.text.text(), sources);
    }

    /// Call when the sources changed under an unchanged draft (catalog finished loading).
    pub fn reload(&mut self, sources: &Sources<'_>) {
        self.items = if self.alias_menu {
            autocomplete::alias_items(sources.aliases)
        } else {
            autocomplete::suggest(self.text.text(), sources)
        };
        self.selected = self.selected.min(self.items.len().saturating_sub(1));
    }

    /// The aliases drop-down button.
    pub fn toggle_aliases(&mut self, sources: &Sources<'_>) {
        if self.alias_menu() {
            self.refresh(sources);
            self.dismissed = true;
        } else {
            self.items = autocomplete::alias_items(sources.aliases);
            self.alias_menu = true;
            self.dismissed = false;
            self.selected = 0;
        }
    }

    pub fn key(&mut self, key: NavKey) -> Outcome {
        let count = self.list().len();
        match key {
            NavKey::Up if count > 0 => {
                self.selected = (self.selected + count - 1) % count;
                Outcome::Handled
            }
            NavKey::Down if count > 0 => {
                self.selected = (self.selected + 1) % count;
                Outcome::Handled
            }
            NavKey::Up | NavKey::Down => Outcome::Ignored,
            NavKey::Tab => match self.list().get(self.selected).and_then(Item::completion) {
                Some(text) => self.set_text(&text),
                // Never let Tab move the focus out of the field.
                None => Outcome::Handled,
            },
            NavKey::Escape => {
                if count > 0 {
                    self.dismissed = true;
                    self.alias_menu = false;
                    Outcome::Handled
                } else {
                    self.close();
                    Outcome::Close
                }
            }
            NavKey::Enter => {
                let slash = autocomplete::is_slash(self.text.text());
                // "/calc 2+2" is sent as typed, not replaced by the highlighted command.
                let has_args = slash && self.text.text().trim_start().contains(' ');
                if count > 0 && !has_args {
                    self.pick(self.selected)
                } else {
                    self.send_draft()
                }
            }
        }
    }

    /// Runs row `index` of the list (Enter or click).
    pub fn pick(&mut self, index: usize) -> Outcome {
        let Some(item) = self.list().get(index).cloned() else {
            return Outcome::Ignored;
        };
        if item.requires_args {
            return self.set_text(&format!("{} ", item.title));
        }
        let draft = self.text.text().trim().to_string();
        let typed = !self.alias_menu && !draft.is_empty() && !autocomplete::is_slash(&draft);
        let query = if typed { draft } else { item.title.clone() };
        self.submit(query, item.intent)
    }

    fn send_draft(&mut self) -> Outcome {
        let draft = self.text.text().trim().to_string();
        if draft.is_empty() {
            return Outcome::Ignored;
        }
        let intent = match draft.strip_prefix('>') {
            Some(rest) => Intent::Slash(format!("/{}", rest.trim_start())),
            None if draft.starts_with('/') => Intent::Slash(draft.clone()),
            None => Intent::Ask(draft.clone()),
        };
        self.submit(draft, intent)
    }

    fn submit(&mut self, query: String, intent: Intent) -> Outcome {
        self.text = TextBox::new();
        self.items.clear();
        self.selected = 0;
        self.alias_menu = false;
        Outcome::Submit(Submit { query, intent })
    }

    fn set_text(&mut self, text: &str) -> Outcome {
        self.text = TextBox::from_text(text);
        self.alias_menu = false;
        Outcome::Edited
    }
}

#[cfg(test)]
mod tests;
