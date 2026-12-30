//! Taskbar hiding and its safety net (docs/architecture.md, Taskbar safety): a journal file, a worker
//! thread that talks to Explorer with timeouts, and a guard process outside our process tree that
//! puts everything back.

pub mod coexist;
pub mod explorer;
pub mod guard;
pub mod journal;
pub mod worker;

use echo_core::taskbar_state::Snapshot;
use std::path::Path;

pub type Res<T> = Result<T, String>;

/// Everything we ask Explorer to do. The real one talks to Win32; the dry-run one only logs.
pub trait Api: Send {
    fn capture(&self) -> Res<Snapshot>;
    /// Auto-hide on and the taskbar windows hidden.
    fn hide(&self, snap: &Snapshot) -> Res<()>;
    /// Hide again after Explorer recreated its windows.
    fn rehide(&self) -> Res<()>;
    /// Is some Explorer taskbar on screen?
    fn shown(&self) -> bool {
        false
    }
    /// Is Start or a shell flyout in front?
    fn flyout_in_front(&self) -> bool {
        false
    }
    /// Put back exactly what the snapshot says.
    fn restore(&self, snap: &Snapshot) -> Res<()>;
}

/// `ECHO_TASKBAR_DRYRUN=1` makes every process of this tree log instead of touching Explorer.
pub fn dry_run() -> bool {
    std::env::var_os("ECHO_TASKBAR_DRYRUN").is_some_and(|v| v == "1")
}

pub fn api_from_env() -> Box<dyn Api> {
    if dry_run() || crate::quiet::in_test() {
        Box::new(explorer::DryRunApi)
    } else {
        Box::new(explorer::RealApi)
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Restored {
    /// No journal: nothing was hidden by us.
    NothingToDo,
    Done,
    /// The journal was unreadable; defaults (everything visible) were applied.
    DoneFromDefaults,
}

/// Puts the taskbar back as the journal says and deletes it. A failure keeps the journal for a retry.
pub fn restore_from_journal(dir: &Path, api: &dyn Api) -> Res<Restored> {
    match journal::read(dir) {
        journal::Read::Missing => Ok(Restored::NothingToDo),
        journal::Read::Ok(snap) => {
            api.restore(&snap)?;
            journal::remove(dir).map_err(|e| format!("cannot delete the journal: {e}"))?;
            Ok(Restored::Done)
        }
        journal::Read::Corrupt(why) => {
            // Better a visible default taskbar than a hidden one: keep the bad file for the owner to look at.
            let snap = Snapshot { abm_state: 0, main_visible: true, secondary_visible: vec![] };
            api.restore(&snap)?;
            journal::quarantine(dir).map_err(|e| format!("cannot move the broken journal ({why}): {e}"))?;
            Ok(Restored::DoneFromDefaults)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Records what was asked; can be told to fail.
    #[derive(Default)]
    struct Fake {
        calls: Mutex<Vec<String>>,
        fail_restore: bool,
    }
    impl Api for std::sync::Arc<Fake> {
        fn capture(&self) -> Res<Snapshot> {
            Ok(Snapshot { abm_state: 2, main_visible: true, secondary_visible: vec![true] })
        }
        fn hide(&self, _: &Snapshot) -> Res<()> {
            self.calls.lock().unwrap().push("hide".into());
            Ok(())
        }
        fn rehide(&self) -> Res<()> {
            Ok(())
        }
        fn restore(&self, s: &Snapshot) -> Res<()> {
            if self.fail_restore {
                return Err("explorer is down".into());
            }
            self.calls.lock().unwrap().push(format!("restore {}", s.to_text().replace('\n', "|")));
            Ok(())
        }
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("echo-taskbar-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn no_journal_means_nothing_to_do() {
        let d = temp_dir("none");
        let f = std::sync::Arc::new(Fake::default());
        assert_eq!(restore_from_journal(&d, &f), Ok(Restored::NothingToDo));
        assert!(f.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn restore_applies_journal_and_deletes_it() {
        let d = temp_dir("ok");
        let f = std::sync::Arc::new(Fake::default());
        let snap = f.capture().unwrap();
        journal::write(&d, &snap).unwrap();
        assert!(journal::exists(&d));
        assert_eq!(restore_from_journal(&d, &f), Ok(Restored::Done));
        assert!(!journal::exists(&d));
        assert_eq!(f.calls.lock().unwrap()[0], format!("restore {}", snap.to_text().replace('\n', "|")));
    }

    #[test]
    fn failed_restore_keeps_the_journal_for_a_retry() {
        let d = temp_dir("fail");
        let f = std::sync::Arc::new(Fake { fail_restore: true, ..Default::default() });
        journal::write(&d, &f.capture().unwrap()).unwrap();
        assert!(restore_from_journal(&d, &f).is_err());
        assert!(journal::exists(&d), "journal must survive a failed restore");
    }

    #[test]
    fn corrupt_journal_restores_defaults_and_is_kept_aside() {
        let d = temp_dir("corrupt");
        std::fs::write(journal::path(&d), "not a journal").unwrap();
        let f = std::sync::Arc::new(Fake::default());
        assert_eq!(restore_from_journal(&d, &f), Ok(Restored::DoneFromDefaults));
        assert!(!journal::exists(&d));
        assert!(d.join("taskbar.txt.broken").exists());
        assert!(f.calls.lock().unwrap()[0].contains("main 1"));
    }

    #[test]
    fn journal_write_replaces_existing_and_leaves_no_temp() {
        let d = temp_dir("atomic");
        let a = Snapshot { abm_state: 0, main_visible: true, secondary_visible: vec![] };
        let b = Snapshot { abm_state: 3, main_visible: false, secondary_visible: vec![true, true] };
        journal::write(&d, &a).unwrap();
        journal::write(&d, &b).unwrap();
        assert_eq!(journal::read(&d), journal::Read::Ok(b));
        let names: Vec<_> = std::fs::read_dir(&d).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names.len(), 1, "{names:?}");
    }
}
