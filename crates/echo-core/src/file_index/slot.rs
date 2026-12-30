//! Holds the current snapshot and drops it after a quiet period. The clock is injected.

use std::sync::Arc;
use std::time::Duration;

use super::Index;

#[derive(Default)]
pub struct IndexSlot {
    index: Option<Arc<Index>>,
    last_used: Duration,
}

impl IndexSlot {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_loaded(&self) -> bool {
        self.index.is_some()
    }

    /// Publish a snapshot (counts as a use).
    pub fn set(&mut self, index: Index, now: Duration) {
        self.index = Some(Arc::new(index));
        self.last_used = now;
    }

    /// Swap in a rescanned snapshot without counting it as a use.
    pub fn replace(&mut self, index: Index) {
        self.index = Some(Arc::new(index));
    }

    /// The snapshot for a search; resets the idle timer.
    pub fn get(&mut self, now: Duration) -> Option<Arc<Index>> {
        if self.index.is_some() {
            self.last_used = now;
        }
        self.index.clone()
    }

    /// Read without touching the idle timer (status, background checks).
    pub fn peek(&self) -> Option<&Arc<Index>> {
        self.index.as_ref()
    }

    /// Drop the snapshot when nothing used it for `idle`. Returns true when it was dropped.
    pub fn unload_if_idle(&mut self, now: Duration, idle: Duration) -> bool {
        if self.index.is_some() && now.saturating_sub(self.last_used) >= idle {
            self.index = None;
            return true;
        }
        false
    }

    /// Time until the snapshot becomes idle, for a one-shot timer; `None` when unloaded.
    pub fn unload_in(&self, now: Duration, idle: Duration) -> Option<Duration> {
        self.index.as_ref()?;
        Some(idle.saturating_sub(now.saturating_sub(self.last_used)))
    }
}
