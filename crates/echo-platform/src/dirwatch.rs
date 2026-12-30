//! "Something in this folder changed", without polling: a thread asleep on a change
//! notification. Reading only; nothing on the desktop is touched.

use std::path::Path;
use std::thread::JoinHandle;
use std::time::Duration;

use windows::core::{Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows::Win32::Storage::FileSystem::{
    FindCloseChangeNotification, FindFirstChangeNotificationW, FindNextChangeNotification,
    FILE_NOTIFY_CHANGE_FILE_NAME, FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE,
};
use windows::Win32::System::Threading::{CreateEventW, SetEvent, WaitForMultipleObjects, INFINITE};

/// Stops watching when dropped.
pub struct DirWatch {
    stop: HANDLE,
    join: Option<JoinHandle<()>>,
}

/// Calls `changed` on the watcher thread once the folder has been quiet for `settle` after a change.
pub fn watch(dir: &Path, settle: Duration, mut changed: impl FnMut() + Send + 'static) -> Result<DirWatch> {
    // SAFETY: a manual-reset, unnamed event owned by the returned value.
    let stop = unsafe { CreateEventW(None, true, false, PCWSTR::null()) }?;
    let filter = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_LAST_WRITE | FILE_NOTIFY_CHANGE_SIZE;
    // SAFETY: the path outlives the call; the handle is closed by the thread.
    let notify = unsafe { FindFirstChangeNotificationW(&HSTRING::from(dir), false, filter) };
    let notify = match notify {
        Ok(handle) => handle,
        Err(e) => {
            // SAFETY: our own event, not shared yet.
            let _ = unsafe { CloseHandle(stop) };
            return Err(e);
        }
    };
    let handles = [stop.0 as usize, notify.0 as usize];
    let settle = u32::try_from(settle.as_millis()).unwrap_or(1000);
    let join = std::thread::Builder::new().name("echo-dirwatch".into()).spawn(move || {
        let handles = handles.map(|h| HANDLE(h as *mut _));
        let mut pending = false;
        loop {
            let timeout = if pending { settle } else { INFINITE };
            // SAFETY: both handles live until this loop ends.
            let woke = unsafe { WaitForMultipleObjects(&handles, false, timeout) };
            if woke.0 == WAIT_OBJECT_0.0 + 1 {
                pending = true;
                // SAFETY: re-arms the live notification handle.
                if unsafe { FindNextChangeNotification(handles[1]) }.is_err() {
                    break;
                }
            } else if pending && woke == windows::Win32::Foundation::WAIT_TIMEOUT {
                pending = false;
                changed();
            } else {
                break;
            }
        }
        // SAFETY: closed once, by the only thread that waits on it.
        let _ = unsafe { FindCloseChangeNotification(handles[1]) };
    });
    let watch = DirWatch { stop, join: join.ok() };
    Ok(watch)
}

impl Drop for DirWatch {
    fn drop(&mut self) {
        // SAFETY: our own event; closed after the waiting thread has ended.
        unsafe {
            let _ = SetEvent(self.stop);
            if let Some(join) = self.join.take() {
                let _ = join.join();
            }
            let _ = CloseHandle(self.stop);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    #[test]
    fn a_written_file_is_reported_once_it_settles() {
        let dir = std::env::temp_dir().join(format!("echo-dirwatch-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, rx) = mpsc::channel();
        let watching = watch(&dir, Duration::from_millis(100), move || {
            let _ = tx.send(());
        })
        .unwrap();
        std::fs::write(dir.join("a.txt"), "1").unwrap();
        rx.recv_timeout(Duration::from_secs(10)).expect("no change reported");
        assert!(rx.recv_timeout(Duration::from_millis(400)).is_err(), "one report per burst");
        drop(watching);
        let _ = std::fs::remove_dir_all(dir);
    }
}
