//! Workstation session actions behind a trait so unit tests use a fake and never lock the PC.

pub trait Workstation: Send + Sync {
    fn lock(&self) -> Result<(), String>;
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SystemWorkstation;

impl Workstation for SystemWorkstation {
    fn lock(&self) -> Result<(), String> {
        lock_os()
    }
}

pub fn lock_workstation_with(ws: &dyn Workstation) -> Result<(), String> {
    ws.lock()
}

pub fn lock_workstation() -> Result<(), String> {
    lock_workstation_with(&SystemWorkstation)
}

#[cfg(windows)]
fn lock_os() -> Result<(), String> {
    if crate::quiet::quiet() {
        crate::quiet::blocked("lock", "workstation", "");
        return Ok(());
    }
    // SAFETY: `LockWorkStation` takes no pointers or handles and asks Windows to lock the active session.
    unsafe { windows::Win32::System::Shutdown::LockWorkStation() }.map_err(|e| e.to_string())
}

#[cfg(not(windows))]
fn lock_os() -> Result<(), String> {
    Err("Lock workstation is only supported on Windows".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct FakeWorkstation {
        calls: AtomicUsize,
        result: Result<(), String>,
    }

    impl Workstation for FakeWorkstation {
        fn lock(&self) -> Result<(), String> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            self.result.clone()
        }
    }

    #[test]
    fn lock_workstation_delegates_to_trait_without_touching_os() {
        let ok_ws = FakeWorkstation { calls: AtomicUsize::new(0), result: Ok(()) };
        assert_eq!(lock_workstation_with(&ok_ws), Ok(()));
        assert_eq!(ok_ws.calls.load(Ordering::Relaxed), 1);

        let err_ws = FakeWorkstation { calls: AtomicUsize::new(0), result: Err("session locked denied".into()) };
        assert_eq!(lock_workstation_with(&err_ws), Err("session locked denied".into()));
        assert_eq!(err_ws.calls.load(Ordering::Relaxed), 1);
    }
}
