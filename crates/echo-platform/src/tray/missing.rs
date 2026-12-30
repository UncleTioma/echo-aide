//! Which programs to ask for their tray icon again. An icon that went past us never comes back by
//! itself, but `TaskbarCreated` makes a program send it anew. Broadcasting that has a price (some
//! programs only delete their icon on it, all of them redraw), so it is sent only to the windows
//! of programs that Windows has seen an icon of, that run, and that sent us none.

use std::collections::HashMap;
use std::time::{Duration, Instant};

/// A program may have given its icon up for good; it is not asked for ever.
const MAX_ASKS: u8 = 2;

pub(crate) struct Running {
    pub pid: u32,
    pub exe: String,
    pub age: Duration,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct Plan {
    pub ask: Vec<u32>,
    /// All that lack an icon and are not just starting, asked or not.
    pub lack: Vec<u32>,
    /// Some programs have only just started and may still send theirs: look again.
    pub later: bool,
}

pub(crate) struct Asker {
    asked: HashMap<u32, (u8, Instant)>,
    /// A program younger than this is still starting.
    pub settle: Duration,
    /// Time between two questions to one program.
    pub gap: Duration,
}

impl Asker {
    pub fn new(settle: Duration, gap: Duration) -> Asker {
        Asker { asked: HashMap::new(), settle, gap }
    }

    /// Everybody has just been asked.
    pub fn reset(&mut self) {
        self.asked.clear();
    }

    /// `lacks`: the program is known for a tray icon and we have none of it.
    pub fn plan(&mut self, running: &[Running], mut lacks: impl FnMut(&Running) -> bool, now: Instant) -> Plan {
        self.asked.retain(|pid, _| running.iter().any(|r| r.pid == *pid));
        let mut plan = Plan::default();
        for r in running.iter().filter(|r| lacks(r)) {
            if r.age < self.settle {
                plan.later = true;
                continue;
            }
            plan.lack.push(r.pid);
            let (count, at) = self.asked.get(&r.pid).copied().unwrap_or((0, now));
            if count >= MAX_ASKS || (count > 0 && now.saturating_duration_since(at) < self.gap) {
                continue;
            }
            self.asked.insert(r.pid, (count + 1, now));
            plan.ask.push(r.pid);
        }
        plan
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_silent_program_is_asked_twice_at_most_and_a_new_one_not_yet() {
        let run = |pid, exe: &str, age| Running { pid, exe: exe.into(), age: Duration::from_secs(age) };
        let list = [run(1, "a", 60), run(2, "b", 60), run(3, "c", 1)];
        let mut asker = Asker::new(Duration::from_secs(10), Duration::from_secs(20));
        let t = Instant::now();
        let mut at = |s: u64| asker.plan(&list, |r| r.exe != "b", t + Duration::from_secs(s));
        assert_eq!(at(0), Plan { ask: vec![1], lack: vec![1], later: true });
        assert!(at(5).ask.is_empty());
        assert_eq!(at(21).ask, [1]);
        assert_eq!(at(100), Plan { ask: vec![], lack: vec![1], later: true });
        // The program was started again under the same number.
        asker.plan(&[], |_| true, t);
        assert_eq!(asker.plan(&list[..1], |_| true, t).ask, [1]);
    }
}
