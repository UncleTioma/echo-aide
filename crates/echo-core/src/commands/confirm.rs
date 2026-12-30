//! Confirmation of dangerous commands as a pure state machine. The UI shows the request, the
//! caller feeds answers and time; nothing here blocks or sleeps. The safe default is "no":
//! timeout, cancel and unknown ids never approve.

use std::collections::{BTreeMap, HashMap};

/// Seconds a request stays open (Go: 60).
pub const DEFAULT_TIMEOUT_MS: u64 = 60_000;

/// What the UI needs to show (Go `ConfirmRequestPayload`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ConfirmRequest {
    pub action_id: String,
    pub command_name: String,
    pub command_preview: String,
    pub params: BTreeMap<String, String>,
    pub timeout_secs: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ConfirmOutcome {
    Approved,
    Rejected,
    TimedOut,
    Cancelled,
}

impl ConfirmOutcome {
    pub fn is_approved(self) -> bool {
        self == ConfirmOutcome::Approved
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ConfirmError {
    /// An action id can wait only once.
    Duplicate,
}

#[derive(Clone, Debug)]
struct Pending {
    deadline_ms: u64,
    command_name: String,
    preview: String,
}

/// The command that was approved; the caller must run exactly this and nothing else.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Decision {
    pub action_id: String,
    pub command_name: String,
    pub preview: String,
    pub outcome: ConfirmOutcome,
}

#[derive(Debug)]
pub struct ConfirmationManager {
    pending: HashMap<String, Pending>,
    timeout_ms: u64,
}

impl Default for ConfirmationManager {
    fn default() -> Self {
        Self { pending: HashMap::new(), timeout_ms: DEFAULT_TIMEOUT_MS }
    }
}

impl ConfirmationManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_timeout_ms(&mut self, ms: u64) {
        self.timeout_ms = ms;
    }

    /// Opens a request. `now_ms` is any monotonic clock the caller uses consistently.
    pub fn request(
        &mut self,
        now_ms: u64,
        action_id: &str,
        command_name: &str,
        preview: &str,
        params: BTreeMap<String, String>,
    ) -> Result<ConfirmRequest, ConfirmError> {
        if self.pending.contains_key(action_id) {
            return Err(ConfirmError::Duplicate);
        }
        self.pending.insert(
            action_id.to_string(),
            Pending {
                deadline_ms: now_ms.saturating_add(self.timeout_ms),
                command_name: command_name.to_string(),
                preview: preview.to_string(),
            },
        );
        Ok(ConfirmRequest {
            action_id: action_id.to_string(),
            command_name: command_name.to_string(),
            command_preview: preview.to_string(),
            params,
            timeout_secs: self.timeout_ms / 1000,
        })
    }

    fn finish(&mut self, action_id: &str, outcome: ConfirmOutcome) -> Option<Decision> {
        let p = self.pending.remove(action_id)?;
        Some(Decision { action_id: action_id.to_string(), command_name: p.command_name, preview: p.preview, outcome })
    }

    /// The user's answer. `None` when the id is not waiting (late, repeated or invented answers
    /// do nothing; Go returned false).
    pub fn respond(&mut self, now_ms: u64, action_id: &str, approved: bool) -> Option<Decision> {
        if let Some(p) = self.pending.get(action_id) {
            if now_ms >= p.deadline_ms {
                return self.finish(action_id, ConfirmOutcome::TimedOut);
            }
        }
        self.finish(action_id, if approved { ConfirmOutcome::Approved } else { ConfirmOutcome::Rejected })
    }

    pub fn cancel(&mut self, action_id: &str) -> Option<Decision> {
        self.finish(action_id, ConfirmOutcome::Cancelled)
    }

    /// Closes every request whose time is up.
    pub fn expire(&mut self, now_ms: u64) -> Vec<Decision> {
        let mut due: Vec<String> =
            self.pending.iter().filter(|(_, p)| now_ms >= p.deadline_ms).map(|(id, _)| id.clone()).collect();
        due.sort();
        due.into_iter().filter_map(|id| self.finish(&id, ConfirmOutcome::TimedOut)).collect()
    }

    /// When the UI loop must wake up next; `None` when nothing is waiting (no polling).
    pub fn next_deadline(&self) -> Option<u64> {
        self.pending.values().map(|p| p.deadline_ms).min()
    }

    pub fn is_pending(&self, action_id: &str) -> bool {
        self.pending.contains_key(action_id)
    }

    pub fn len(&self) -> usize {
        self.pending.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(m: &mut ConfirmationManager, now: u64, id: &str) -> ConfirmRequest {
        m.request(now, id, "docker_rebuild", "docker compose up", BTreeMap::new()).unwrap()
    }

    #[test]
    fn approve() {
        let mut m = ConfirmationManager::new();
        let r = req(&mut m, 0, "act_1");
        assert_eq!(r.timeout_secs, 60);
        assert_eq!(r.command_name, "docker_rebuild");
        let d = m.respond(50, "act_1", true).unwrap();
        assert!(d.outcome.is_approved());
        assert_eq!(d.preview, "docker compose up");
        assert!(m.is_empty());
    }

    #[test]
    fn reject() {
        let mut m = ConfirmationManager::new();
        req(&mut m, 0, "act_2");
        assert_eq!(m.respond(50, "act_2", false).unwrap().outcome, ConfirmOutcome::Rejected);
    }

    #[test]
    fn timeout_never_approves() {
        let mut m = ConfirmationManager::new();
        m.set_timeout_ms(50);
        req(&mut m, 1000, "act_3");
        assert_eq!(m.next_deadline(), Some(1050));
        assert!(m.expire(1049).is_empty());
        let d = m.expire(1050);
        assert_eq!(d.len(), 1);
        assert_eq!(d[0].outcome, ConfirmOutcome::TimedOut);
        assert_eq!(m.next_deadline(), None);
    }

    #[test]
    fn late_approval_is_a_timeout() {
        let mut m = ConfirmationManager::new();
        m.set_timeout_ms(50);
        req(&mut m, 0, "a");
        let d = m.respond(51, "a", true).unwrap();
        assert_eq!(d.outcome, ConfirmOutcome::TimedOut);
    }

    #[test]
    fn unknown_repeated_and_duplicate() {
        let mut m = ConfirmationManager::new();
        assert!(m.respond(0, "nope", true).is_none());
        req(&mut m, 0, "a");
        assert_eq!(m.request(0, "a", "x", "y", BTreeMap::new()).unwrap_err(), ConfirmError::Duplicate);
        assert!(m.respond(1, "a", true).is_some());
        assert!(m.respond(2, "a", true).is_none());
    }

    #[test]
    fn cancel() {
        let mut m = ConfirmationManager::new();
        req(&mut m, 0, "a");
        assert_eq!(m.cancel("a").unwrap().outcome, ConfirmOutcome::Cancelled);
        assert!(m.cancel("a").is_none());
    }
}
