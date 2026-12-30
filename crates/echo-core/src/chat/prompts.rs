//! Prompts sent from the chat field, walked with Up and Down. Kept in memory only, as in old Echo.

pub const MAX_PROMPTS: usize = 50;

#[derive(Debug, Default)]
pub struct PromptHistory {
    /// Oldest first.
    items: Vec<String>,
    /// The prompt in the field; `None` while the user's own text is there.
    at: Option<usize>,
    draft: String,
}

impl PromptHistory {
    pub fn record(&mut self, prompt: &str) {
        self.at = None;
        self.draft.clear();
        let prompt = prompt.trim();
        if prompt.is_empty() || self.items.last().is_some_and(|last| last == prompt) {
            return;
        }
        if self.items.len() == MAX_PROMPTS {
            self.items.remove(0);
        }
        self.items.push(prompt.into());
    }

    /// The older prompt; `text` is what the field holds now. `None` when there is nothing older.
    pub fn previous(&mut self, text: &str) -> Option<&str> {
        self.settle(text);
        let to = match self.at {
            Some(at) => at.checked_sub(1)?,
            None => {
                let last = self.items.len().checked_sub(1)?;
                self.draft = text.into();
                last
            }
        };
        self.at = Some(to);
        Some(&self.items[to])
    }

    /// The newer prompt, then the unsent draft. `None` when history is not being walked.
    pub fn next(&mut self, text: &str) -> Option<&str> {
        self.settle(text);
        let to = self.at? + 1;
        self.at = (to < self.items.len()).then_some(to);
        Some(self.at.map_or(self.draft.as_str(), |at| self.items[at].as_str()))
    }

    /// An edited prompt is the user's own text from then on.
    fn settle(&mut self, text: &str) {
        self.at = self.at.filter(|&at| self.items[at] == text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled(prompts: &[&str]) -> PromptHistory {
        let mut h = PromptHistory::default();
        prompts.iter().for_each(|p| h.record(p));
        h
    }

    #[test]
    fn walks_back_and_returns_to_the_draft() {
        let mut h = filled(&["one", "two"]);
        assert_eq!(h.next("draft"), None, "Down keeps what is typed");
        assert_eq!(h.previous("draft"), Some("two"));
        assert_eq!(h.previous("two"), Some("one"));
        assert_eq!(h.previous("one"), None, "stays on the oldest");
        assert_eq!(h.next("one"), Some("two"));
        assert_eq!(h.next("two"), Some("draft"));
        assert_eq!(h.next("draft"), None);
        assert_eq!(h.previous("draft"), Some("two"));
    }

    #[test]
    fn an_edited_prompt_becomes_the_draft() {
        let mut h = filled(&["one", "two"]);
        h.previous("");
        assert_eq!(h.previous("two"), Some("one"));
        assert_eq!(h.next("one more"), None);
        assert_eq!(h.previous("one more"), Some("two"));
        assert_eq!(h.next("two"), Some("one more"));
    }

    #[test]
    fn repeats_and_blanks_are_skipped_and_the_oldest_drop_out() {
        let mut h = filled(&["a", " a ", "  ", "b"]);
        assert_eq!(h.items, ["a", "b"]);
        assert_eq!(filled(&[]).previous("x"), None);
        (0..60).for_each(|i| h.record(&i.to_string()));
        assert_eq!(h.items.len(), MAX_PROMPTS);
        assert_eq!((h.items[0].as_str(), h.items[49].as_str()), ("10", "59"));
        h.previous("draft");
        h.record("sent");
        assert_eq!(h.previous(""), Some("sent"), "sending starts from the newest again");
    }
}
