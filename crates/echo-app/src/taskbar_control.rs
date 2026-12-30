//! Hides or restores the Windows taskbar as the "Mode" setting says. The worker thread does the
//! work; this only posts to it and holds the claim against the old Echo.

use echo_core::taskbar_state::{hide_decision, hiding_requested, HideDecision};
use echo_platform::taskbar::{self, coexist, worker::Taskbar};
use echo_platform::{info, warn};
use std::path::{Path, PathBuf};
use std::time::Duration;

const RESTORE_WAIT: Duration = Duration::from_secs(5);

pub struct TaskbarControl {
    dir: PathBuf,
    worker: Option<Taskbar>,
    claim: Option<coexist::BarClaim>,
    hiding: bool,
}

impl TaskbarControl {
    pub fn new(dir: &Path) -> Self {
        Self { dir: dir.to_path_buf(), worker: None, claim: None, hiding: false }
    }

    /// Called at start and after every settings change.
    pub fn apply(&mut self, shell_mode: &str) {
        let env = std::env::var("ECHO_HIDE_TASKBAR").ok();
        let wanted = hiding_requested(shell_mode, env.as_deref());
        if wanted == self.hiding {
            return;
        }
        if wanted {
            self.hide();
        } else {
            info!("taskbar: mode \"{shell_mode}\", giving it back");
            self.restore();
        }
    }

    fn hide(&mut self) {
        let dry = taskbar::dry_run();
        // A dry run touches nothing, so tests may run beside the old Echo.
        let ignore_old = dry && std::env::var_os("ECHO_TASKBAR_IGNORE_OLD").is_some_and(|v| v == "1");
        // Our own claim is the old Echo's mutex: do not read it as the old Echo.
        let mut facts = coexist::facts();
        facts.bar_active &= self.claim.is_none();
        if let HideDecision::Refuse(why) = hide_decision(false, true, ignore_old, facts) {
            warn!("taskbar: not hiding, {why}");
            return;
        }
        // A dry run must not make the old Echo refuse to start.
        if !dry && self.claim.is_none() {
            self.claim = coexist::claim();
            if self.claim.is_none() {
                warn!("taskbar: not hiding, another Echo bar has just claimed the taskbar");
                return;
            }
        }
        if self.worker.is_none() {
            match Taskbar::start(self.dir.clone(), taskbar::api_from_env()) {
                Ok(tb) => self.worker = Some(tb),
                Err(e) => {
                    warn!("taskbar: worker did not start: {e}");
                    self.claim = None;
                    return;
                }
            }
        }
        if let Some(tb) = &self.worker {
            drop(tb.hide()); // the worker logs the outcome
            self.hiding = true;
        }
    }

    fn restore(&mut self) {
        self.hiding = false;
        let back = self.worker.as_ref().is_none_or(|tb| tb.restore_and_wait(RESTORE_WAIT));
        if back {
            // Only now may the old Echo take the taskbar.
            self.claim = None;
        } else {
            warn!("taskbar not restored; the guard will do it on exit");
        }
    }

    /// Our own exit: put the taskbar back before the guard has to.
    pub fn finish(&mut self) {
        if self.worker.is_some() {
            self.restore();
        }
    }
}
