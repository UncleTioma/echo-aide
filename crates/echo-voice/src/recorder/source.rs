use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use echo_core::voice::{resolve_mic_choice, MicDevice, ResolvedMic};

use crate::capture::level::{Level, LevelMeter};

/// Abstraction over active audio capture endpoint listing so tests can inject a fake list.
pub trait CaptureDeviceEnumerator: Send + Sync {
    fn list_capture_devices(&self) -> Vec<MicDevice>;
}

/// Test double for [`CaptureDeviceEnumerator`].
#[derive(Default)]
pub struct FakeDeviceEnumerator {
    devices: Mutex<Vec<MicDevice>>,
}

impl FakeDeviceEnumerator {
    pub fn new(devices: Vec<MicDevice>) -> Self {
        Self { devices: Mutex::new(devices) }
    }

    pub fn set_devices(&self, devices: Vec<MicDevice>) {
        *self.devices.lock().unwrap_or_else(|e| e.into_inner()) = devices;
    }
}

impl CaptureDeviceEnumerator for FakeDeviceEnumerator {
    fn list_capture_devices(&self) -> Vec<MicDevice> {
        self.devices.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

#[cfg(windows)]
#[derive(Default)]
pub struct WindowsDeviceEnumerator;

#[cfg(windows)]
impl CaptureDeviceEnumerator for WindowsDeviceEnumerator {
    fn list_capture_devices(&self) -> Vec<MicDevice> {
        crate::devices::list_devices(crate::devices::DeviceKind::Capture)
            .map(|list| {
                list.into_iter()
                    .map(|d| MicDevice { id: d.id, name: d.name, is_default: d.is_default })
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// Resolves the microphone endpoint using an enumerator before opening WASAPI.
pub fn resolve_mic_target(enumerator: &dyn CaptureDeviceEnumerator, saved: Option<&str>) -> Result<ResolvedMic, String> {
    let devices = enumerator.list_capture_devices();
    if devices.is_empty() {
        return Err(echo_core::i18n::tr("Microphone is unavailable").to_string());
    }
    Ok(resolve_mic_choice(&devices, saved.unwrap_or(""), -1))
}

pub trait CaptureSource: Send + Sync {
    fn start(&self, origin: u64) -> Result<mpsc::Receiver<Vec<i16>>, String>;
    fn stop(&self);
    fn level(&self) -> Level;
    fn device_name(&self) -> String;

    fn error(&self) -> Option<String> {
        None
    }

    fn dropped_ms(&self) -> u64 {
        0
    }

    fn reconnected(&self) -> bool {
        false
    }

    /// Notice emitted when a saved device is missing and capture fell back to default.
    fn fallback_note(&self) -> Option<String> {
        None
    }
}

pub type SourceFactory = Arc<dyn Fn() -> Arc<dyn CaptureSource> + Send + Sync>;

/// Synthetic capture source for tests: emits configured PCM blocks at an interval.
pub struct FakeSource {
    samples: Vec<i16>,
    block_size: usize,
    interval: Duration,
    hold_open: bool,
    device_name: String,
    start_error: Option<String>,
    stream_error: Option<String>,
    dropped_ms: u64,
    reconnected: bool,
    fallback_note: Option<String>,
    level: Arc<LevelMeter>,
    stop_signal: Arc<(Mutex<bool>, Condvar)>,
    stopped: AtomicBool,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl FakeSource {
    pub fn new(samples: Vec<i16>) -> Self {
        Self {
            samples,
            block_size: 1600,
            interval: Duration::from_millis(1),
            hold_open: false,
            device_name: "Fake Device".to_string(),
            start_error: None,
            stream_error: None,
            dropped_ms: 0,
            reconnected: false,
            fallback_note: None,
            level: Arc::new(LevelMeter::default()),
            stop_signal: Arc::new((Mutex::new(false), Condvar::new())),
            stopped: AtomicBool::new(false),
            thread: Mutex::new(None),
        }
    }

    pub fn with_block_size(mut self, block_size: usize) -> Self {
        self.block_size = block_size.max(1);
        self
    }

    pub fn with_interval(mut self, interval: Duration) -> Self {
        self.interval = interval;
        self
    }

    pub fn with_hold_open(mut self, hold_open: bool) -> Self {
        self.hold_open = hold_open;
        self
    }

    pub fn with_device_name(mut self, name: impl Into<String>) -> Self {
        self.device_name = name.into();
        self
    }

    pub fn with_start_error(mut self, err: impl Into<String>) -> Self {
        self.start_error = Some(err.into());
        self
    }

    pub fn with_stream_error(mut self, err: impl Into<String>) -> Self {
        self.stream_error = Some(err.into());
        self
    }

    pub fn with_dropped_ms(mut self, dropped_ms: u64) -> Self {
        self.dropped_ms = dropped_ms;
        self
    }

    pub fn with_reconnected(mut self, reconnected: bool) -> Self {
        self.reconnected = reconnected;
        self
    }

    pub fn with_fallback_note(mut self, note: impl Into<String>) -> Self {
        self.fallback_note = Some(note.into());
        self
    }
}

impl CaptureSource for FakeSource {
    fn start(&self, _origin: u64) -> Result<mpsc::Receiver<Vec<i16>>, String> {
        if let Some(err) = &self.start_error {
            return Err(err.clone());
        }
        let (tx, rx) = mpsc::channel();
        let samples = self.samples.clone();
        let block = self.block_size.max(1);
        let interval = self.interval;
        let hold_open = self.hold_open;
        let level = Arc::clone(&self.level);
        let stop_signal = Arc::clone(&self.stop_signal);

        let handle = std::thread::Builder::new()
            .name("echo-fake-source".into())
            .spawn(move || {
                for chunk in samples.chunks(block) {
                    if stop_signal.0.lock().is_ok_and(|g| *g) {
                        return;
                    }
                    level.record(chunk);
                    if tx.send(chunk.to_vec()).is_err() {
                        return;
                    }
                    if !interval.is_zero() {
                        let Ok(guard) = stop_signal.0.lock() else {
                            return;
                        };
                        if !*guard {
                            let (guard, _) =
                                stop_signal.1.wait_timeout(guard, interval).unwrap_or_else(|e| e.into_inner());
                            if *guard {
                                return;
                            }
                        }
                    }
                }
                if hold_open {
                    if let Ok(mut guard) = stop_signal.0.lock() {
                        while !*guard {
                            guard = stop_signal.1.wait(guard).unwrap_or_else(|e| e.into_inner());
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;

        if let Ok(mut slot) = self.thread.lock() {
            *slot = Some(handle);
        }
        Ok(rx)
    }

    fn stop(&self) {
        if self.stopped.swap(true, Ordering::AcqRel) {
            return;
        }
        if let Ok(mut guard) = self.stop_signal.0.lock() {
            *guard = true;
            self.stop_signal.1.notify_all();
        }
        if let Ok(mut slot) = self.thread.lock() {
            if let Some(handle) = slot.take() {
                let _ = handle.join();
            }
        }
    }

    fn level(&self) -> Level {
        self.level.get()
    }

    fn device_name(&self) -> String {
        self.device_name.clone()
    }

    fn error(&self) -> Option<String> {
        self.stream_error.clone()
    }

    fn dropped_ms(&self) -> u64 {
        self.dropped_ms
    }

    fn reconnected(&self) -> bool {
        self.reconnected
    }

    fn fallback_note(&self) -> Option<String> {
        self.fallback_note.clone()
    }
}

impl Drop for FakeSource {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(windows)]
pub struct WasapiCaptureSource {
    kind: crate::capture::wasapi::CaptureKind,
    device: Arc<Mutex<Option<String>>>,
    enumerator: Arc<dyn CaptureDeviceEnumerator>,
    fallback_note: Mutex<Option<String>>,
    resolved_name: Mutex<String>,
    handle: Mutex<Option<crate::capture::session::CaptureHandle>>,
    shared: Mutex<Option<Arc<crate::capture::core::SharedState>>>,
}

#[cfg(windows)]
impl WasapiCaptureSource {
    pub fn new(kind: crate::capture::wasapi::CaptureKind, device: Option<String>) -> Self {
        Self::with_shared_device(kind, Arc::new(Mutex::new(device)), Arc::new(WindowsDeviceEnumerator))
    }

    pub fn with_shared_device(
        kind: crate::capture::wasapi::CaptureKind,
        device: Arc<Mutex<Option<String>>>,
        enumerator: Arc<dyn CaptureDeviceEnumerator>,
    ) -> Self {
        Self {
            kind,
            device,
            enumerator,
            fallback_note: Mutex::new(None),
            resolved_name: Mutex::new(String::new()),
            handle: Mutex::new(None),
            shared: Mutex::new(None),
        }
    }
}

#[cfg(windows)]
impl CaptureSource for WasapiCaptureSource {
    fn start(&self, origin: u64) -> Result<mpsc::Receiver<Vec<i16>>, String> {
        use crate::capture::core::CaptureEvent;
        use crate::capture::session::{CaptureConfig, CaptureHandle};
        use crate::capture::wasapi::CaptureKind;

        let chosen = if self.kind == CaptureKind::Microphone {
            let saved = self.device.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let resolved = resolve_mic_target(self.enumerator.as_ref(), saved.as_deref())?;
            if let Ok(mut note) = self.fallback_note.lock() {
                *note = resolved.fallback_note;
            }
            if let Ok(mut name) = self.resolved_name.lock() {
                *name = resolved.active_name;
            }
            resolved.endpoint_id
        } else {
            self.device.lock().unwrap_or_else(|e| e.into_inner()).clone()
        };

        let origin = if origin == 0 { crate::capture::sys::qpc_now() } else { origin };
        let (tx, rx) = mpsc::channel();
        let handle = CaptureHandle::start(
            CaptureConfig { kind: self.kind, device: chosen, origin },
            move |ev| {
                if let CaptureEvent::Chunk { pcm, .. } = ev {
                    let _ = tx.send(pcm);
                }
            },
        )
        .map_err(|e| e.to_string())?;

        if let Ok(mut sh) = self.shared.lock() {
            *sh = Some(Arc::clone(handle.shared()));
        }
        if let Ok(mut slot) = self.handle.lock() {
            *slot = Some(handle);
        }
        Ok(rx)
    }

    fn stop(&self) {
        if let Ok(mut slot) = self.handle.lock() {
            if let Some(handle) = slot.take() {
                handle.stop();
            }
        }
    }

    fn level(&self) -> Level {
        self.shared.lock().ok().and_then(|g| g.as_ref().map(|s| s.level.get())).unwrap_or_default()
    }

    fn device_name(&self) -> String {
        let name = self.shared.lock().ok().and_then(|g| g.as_ref().map(|s| s.name())).unwrap_or_default();
        if !name.is_empty() {
            return name;
        }
        self.resolved_name.lock().map(|g| g.clone()).unwrap_or_default()
    }

    fn error(&self) -> Option<String> {
        self.shared.lock().ok().and_then(|g| g.as_ref().and_then(|s| s.error()))
    }

    fn dropped_ms(&self) -> u64 {
        self.shared.lock().ok().and_then(|g| g.as_ref().map(|s| s.synthesized_ms())).unwrap_or(0)
    }

    fn reconnected(&self) -> bool {
        self.shared
            .lock()
            .ok()
            .and_then(|g| g.as_ref().map(|s| s.reconnects.load(Ordering::Relaxed) > 0))
            .unwrap_or(false)
    }

    fn fallback_note(&self) -> Option<String> {
        self.fallback_note.lock().ok().and_then(|g| g.clone())
    }
}
