//! "A recording is running" flag that others (TTS) can query and subscribe to.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

type Listener = Box<dyn Fn(bool) + Send>;

#[derive(Default)]
struct Inner {
    count: AtomicUsize,
    listeners: Mutex<Vec<Listener>>,
}

impl Inner {
    fn notify(&self, active: bool) {
        for l in self.listeners.lock().unwrap_or_else(|e| e.into_inner()).iter() {
            l(active);
        }
    }
}

/// Shared handle; clones see the same state.
#[derive(Clone, Default)]
pub struct RecordingActivity {
    inner: Arc<Inner>,
}

impl RecordingActivity {
    /// True from the moment capture is being opened until the recording is closed (pause included).
    pub fn is_active(&self) -> bool {
        self.inner.count.load(Ordering::SeqCst) > 0
    }

    /// Called on every change, on the thread that caused it and possibly under recorder locks:
    /// the listener must not block, call back into the recorder or subscribe.
    pub fn subscribe(&self, listener: impl Fn(bool) + Send + 'static) {
        self.inner.listeners.lock().unwrap_or_else(|e| e.into_inner()).push(Box::new(listener));
    }

    /// Marks a recording as running until the guard is dropped.
    pub fn begin(&self) -> ActivityGuard {
        if self.inner.count.fetch_add(1, Ordering::SeqCst) == 0 {
            self.inner.notify(true);
        }
        ActivityGuard(Arc::clone(&self.inner))
    }
}

pub struct ActivityGuard(Arc<Inner>);

impl Drop for ActivityGuard {
    fn drop(&mut self) {
        if self.0.count.fetch_sub(1, Ordering::SeqCst) == 1 {
            self.0.notify(false);
        }
    }
}
