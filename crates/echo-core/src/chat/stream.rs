//! One streamed answer: its state machine, delta coalescing and the request it is built from.

use super::{trim_provider_chat_history, ChatMessage};
use crate::i18n::tr;
use std::time::Duration;

/// Extra field of a message whose answer was cut off; it offers "Continue".
pub const STOPPED_KEY: &str = "stopped";
/// The UI is told about new text at most this often.
pub const FLUSH_EVERY: Duration = Duration::from_millis(125);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    Waiting,
    Streaming,
    Done,
    Cancelled,
    Failed(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Update {
    Delta(String),
    /// Replaces everything this answer has streamed so far.
    Replace(String),
    /// Who answered, and what the user should know about it.
    Answered {
        by: String,
        notice: String,
    },
    Done,
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct Reply {
    pub generation: u64,
    pub session: String,
    /// The assistant message being written.
    pub message: ChatMessage,
    phase: Phase,
    /// Length of the text kept from before this stream.
    base: usize,
}

impl Reply {
    /// Starts an answer, or resumes a cut-off one (its text is kept and appended to).
    pub fn new(generation: u64, session: impl Into<String>, mut message: ChatMessage) -> Reply {
        message.extra.remove(STOPPED_KEY);
        message.fallback_notice.clear();
        let base = message.content.len();
        Reply { generation, session: session.into(), message, phase: Phase::Waiting, base }
    }

    pub fn phase(&self) -> &Phase {
        &self.phase
    }

    pub fn is_live(&self) -> bool {
        matches!(self.phase, Phase::Waiting | Phase::Streaming)
    }

    /// Applies a worker update; `false` when it belongs to another or a finished stream.
    pub fn apply(&mut self, generation: u64, update: Update) -> bool {
        if generation != self.generation || !self.is_live() {
            return false;
        }
        match update {
            Update::Delta(text) => {
                self.message.content.push_str(&text);
                self.phase = Phase::Streaming;
            }
            Update::Replace(text) => {
                self.message.content.truncate(self.base);
                self.message.content.push_str(&text);
                self.phase = Phase::Streaming;
            }
            Update::Answered { by, notice } => {
                // Empty when no provider answered (a command): then none is named.
                self.message.answered_by = by;
                self.message.fallback_notice = notice;
            }
            Update::Done => self.phase = Phase::Done,
            Update::Failed(error) => self.phase = Phase::Failed(error),
        }
        true
    }

    pub fn cancel(&mut self) {
        if self.is_live() {
            self.phase = Phase::Cancelled;
        }
    }

    /// What goes into history once finished; `None` when there is nothing to keep.
    pub fn into_message(self) -> Option<ChatMessage> {
        let mut message = self.message;
        let empty = message.content.trim().is_empty();
        match self.phase {
            Phase::Failed(error) if empty => {
                message.kind = "error".into();
                message.content = error;
            }
            _ if empty => return None,
            Phase::Failed(error) => {
                message.fallback_notice = error;
                message.extra.insert(STOPPED_KEY.into(), true.into());
            }
            Phase::Done => {}
            Phase::Waiting | Phase::Streaming | Phase::Cancelled => {
                message.extra.insert(STOPPED_KEY.into(), true.into());
            }
        }
        Some(message)
    }
}

/// "Continue" is offered for the last message only.
pub fn can_continue(messages: &[ChatMessage]) -> bool {
    messages.last().is_some_and(|m| {
        m.role == "assistant" && m.kind != "error" && m.extra.get(STOPPED_KEY).and_then(|v| v.as_bool()) == Some(true)
    })
}

/// Collects deltas so the UI repaints a few times a second, not once per token.
#[derive(Debug, Default)]
pub struct Coalescer {
    pending: String,
    last: Option<Duration>,
}

impl Coalescer {
    pub fn push(&mut self, delta: &str) {
        self.pending.push_str(delta);
    }

    /// Time left until the pending text is due; `None` when there is nothing pending.
    pub fn wait(&self, now: Duration) -> Option<Duration> {
        if self.pending.is_empty() {
            return None;
        }
        Some(self.last.map_or(Duration::ZERO, |last| (last + FLUSH_EVERY).saturating_sub(now)))
    }

    /// The pending text if it is due.
    pub fn take_due(&mut self, now: Duration) -> Option<String> {
        if self.wait(now)? > Duration::ZERO {
            return None;
        }
        self.last = Some(now);
        Some(std::mem::take(&mut self.pending))
    }

    /// Whatever is left, at the end of the stream.
    pub fn take_all(&mut self) -> Option<String> {
        (!self.pending.is_empty()).then(|| std::mem::take(&mut self.pending))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Turn {
    pub assistant: bool,
    pub text: String,
}

/// The turns sent to a provider. With `continuing`, the cut-off answer is last in `history` and the
/// model is asked to go on from there.
pub fn request_turns(history: &[ChatMessage], provider: &str, limit: i32, continuing: bool) -> Vec<Turn> {
    let mut turns: Vec<Turn> = trim_provider_chat_history(history, provider, limit)
        .into_iter()
        .map(|m| Turn { assistant: m.role == "assistant", text: m.content })
        .skip_while(|t| t.assistant && !continuing)
        .collect();
    if continuing {
        turns.push(Turn {
            assistant: false,
            text: tr("Continue exactly from where you stopped, without repeating anything.").into(),
        });
    }
    turns
}

#[cfg(test)]
mod tests {
    use super::*;

    fn msg(role: &str, content: &str) -> ChatMessage {
        ChatMessage { role: role.into(), content: content.into(), ..Default::default() }
    }
    fn reply() -> Reply {
        Reply::new(7, "s", msg("assistant", ""))
    }

    #[test]
    fn replace_keeps_the_text_from_before_the_stream() {
        let mut r = Reply::new(7, "s", msg("assistant", "kept "));
        r.apply(7, Update::Delta("draft".into()));
        r.apply(7, Update::Replace("final".into()));
        r.apply(7, Update::Answered { by: "ollama".into(), notice: "n".into() });
        r.apply(7, Update::Done);
        let m = r.into_message().unwrap();
        assert_eq!(
            (m.content.as_str(), m.answered_by.as_str(), m.fallback_notice.as_str()),
            ("kept final", "ollama", "n")
        );
    }

    #[test]
    fn streams_to_done() {
        let mut r = reply();
        assert_eq!(*r.phase(), Phase::Waiting);
        assert!(!r.apply(6, Update::Delta("old".into())));
        assert!(r.apply(7, Update::Delta("Hel".into())));
        assert!(r.apply(7, Update::Delta("lo".into())));
        assert_eq!(*r.phase(), Phase::Streaming);
        assert!(r.apply(7, Update::Done));
        assert!(!r.apply(7, Update::Delta("late".into())));
        let m = r.into_message().unwrap();
        assert_eq!(m.content, "Hello");
        assert!(!can_continue(&[m]));
    }

    #[test]
    fn cancel_then_continue() {
        let mut r = reply();
        r.apply(7, Update::Delta("part".into()));
        r.cancel();
        assert!(!r.apply(7, Update::Delta("late".into())));
        let m = r.into_message().unwrap();
        assert!(can_continue(std::slice::from_ref(&m)));
        let mut again = Reply::new(8, "s", m);
        assert!(!can_continue(std::slice::from_ref(&again.message)));
        again.apply(8, Update::Delta(" two".into()));
        again.apply(8, Update::Done);
        assert_eq!(again.into_message().unwrap().content, "part two");
    }

    #[test]
    fn empty_and_failed_answers() {
        let mut r = reply();
        r.cancel();
        assert!(r.into_message().is_none());

        let mut r = reply();
        r.apply(7, Update::Failed("no key".into()));
        let m = r.into_message().unwrap();
        assert_eq!((m.kind.as_str(), m.content.as_str()), ("error", "no key"));
        assert!(!can_continue(&[m]));

        let mut r = reply();
        r.apply(7, Update::Delta("half".into()));
        r.apply(7, Update::Failed("reset".into()));
        let m = r.into_message().unwrap();
        assert_eq!(m.fallback_notice, "reset");
        assert!(can_continue(&[m]));
    }

    #[test]
    fn coalesces_deltas() {
        let ms = Duration::from_millis;
        let mut c = Coalescer::default();
        assert_eq!(c.wait(ms(0)), None);
        c.push("a");
        assert_eq!(c.take_due(ms(10)).as_deref(), Some("a"));
        c.push("b");
        c.push("c");
        assert_eq!(c.take_due(ms(50)), None);
        assert_eq!(c.wait(ms(50)), Some(ms(85)));
        assert_eq!(c.take_due(ms(135)).as_deref(), Some("bc"));
        c.push("d");
        assert_eq!(c.take_all().as_deref(), Some("d"));
        assert_eq!(c.take_all(), None);
    }

    #[test]
    fn request_skips_errors_and_asks_to_continue() {
        let mut error = msg("assistant", "boom");
        error.kind = "error".into();
        let history = [msg("assistant", "hello"), msg("user", "q"), error, msg("assistant", "half")];
        let turns = request_turns(&history, "gemini", 50, false);
        assert_eq!(turns.len(), 2);
        assert!(!turns[0].assistant);
        let turns = request_turns(&history, "gemini", 50, true);
        assert_eq!(turns.last().map(|t| t.assistant), Some(false));
        assert_eq!(turns[turns.len() - 2].text, "half");
    }
}
