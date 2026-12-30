use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering as Atomic};
use std::sync::mpsc::{channel, Receiver};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use super::process::{
    build_args, new_local_key, pick_free_port, prepare_llama_port, DEFAULT_CACHE_RAM_MIB, LOCAL_MODEL_ID,
};
use super::{ChildProcess, LlamaError, LogSink, PortProcesses, ProcessSpawner, SpawnSpec};
use crate::http::{CancelToken, HttpClient, HttpConfig, HttpError};
use crate::providers::openai::{OpenAiConfig, OpenAiProvider};
use crate::providers::{ChatEvent, ChatRequest, ModelInfo, Provider, ProviderError, Secret};
use crate::stream::StreamEvent;

pub const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(5 * 60);
pub const MAX_RESTARTS: u32 = 3;

#[derive(Clone, Debug)]
pub struct LlamaConfig {
    pub binary_path: PathBuf,
    pub model_path: PathBuf,
    /// `0` selects a free ephemeral port on `127.0.0.1` each time the server starts.
    pub port: u16,
    pub cache_ram_mib: u32,
    pub idle_timeout: Option<Duration>,
    pub startup_timeout: Duration,
    pub health_poll_interval: Duration,
    pub health_request_timeout: Duration,
    pub max_restarts: u32,
    pub restart_backoff: Duration,
    pub request_timeout: Duration,
}

impl LlamaConfig {
    pub fn new(binary_path: impl Into<PathBuf>, model_path: impl Into<PathBuf>) -> Self {
        Self {
            binary_path: binary_path.into(),
            model_path: model_path.into(),
            port: 0,
            cache_ram_mib: DEFAULT_CACHE_RAM_MIB,
            idle_timeout: Some(DEFAULT_IDLE_TIMEOUT),
            startup_timeout: Duration::from_secs(10),
            health_poll_interval: Duration::from_millis(200),
            health_request_timeout: Duration::from_millis(500),
            max_restarts: MAX_RESTARTS,
            restart_backoff: Duration::from_millis(500),
            request_timeout: Duration::from_secs(60),
        }
    }
}

/// Times idleness only. Start-up polls and back-off sleeps wait in real time: they must end even
/// when a test holds this clock still.
trait Clock: Send + Sync {
    fn now(&self) -> Instant;
}

struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

struct RuntimeState {
    child: Option<Box<dyn ChildProcess>>,
    port: u16,
    api_key: Secret,
    last_activity: Instant,
    active_requests: usize,
    waiting_for_active: bool,
    #[cfg(test)]
    waiting_for_deadline: bool,
    #[cfg(test)]
    idle_checks: u64,
    last_error: Option<String>,
    shutdown: bool,
    /// An idle watcher runs and will look at the state again. It clears this itself before
    /// leaving: a thread that is about to end still counts as unfinished.
    watching: bool,
}

struct ServerInner {
    config: LlamaConfig,
    spawner: Arc<dyn ProcessSpawner>,
    ports: Arc<dyn PortProcesses>,
    log_sink: LogSink,
    clock: Arc<dyn Clock>,
    /// Serializes start/stop/restart so concurrent requests never spawn two processes.
    start_lock: Mutex<()>,
    state: Mutex<RuntimeState>,
    idle_cv: Condvar,
    #[cfg(test)]
    idle_probe_cv: Condvar,
    idle_thread: Mutex<Option<JoinHandle<()>>>,
    /// Calls of `stop` in progress; a start-up under way gives up for them.
    stopping: AtomicUsize,
}

/// Active lease on a running `LlamaServer` instance. Keeps the idle timer from
/// stopping the server while a request is in flight.
pub struct LlamaLease<'a> {
    inner: &'a ServerInner,
    endpoint: String,
    api_key: Secret,
}

impl LlamaLease<'_> {
    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }

    /// In-memory launch credential for the running instance. Never persist or log.
    pub fn api_key(&self) -> &str {
        self.api_key.expose()
    }
}

impl Drop for LlamaLease<'_> {
    fn drop(&mut self) {
        let mut g = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        g.active_requests = g.active_requests.saturating_sub(1);
        g.last_activity = self.inner.clock.now();
        if g.active_requests == 0 && g.waiting_for_active {
            self.inner.idle_cv.notify_all();
        }
    }
}

pub struct LlamaServer {
    inner: Arc<ServerInner>,
}

impl LlamaServer {
    #[cfg(windows)]
    pub fn new(config: LlamaConfig) -> Self {
        Self::with_backend(config, Arc::new(super::WinProcessSpawner), Arc::new(super::WinPortProcesses))
    }

    pub fn with_backend(config: LlamaConfig, spawner: Arc<dyn ProcessSpawner>, ports: Arc<dyn PortProcesses>) -> Self {
        #[cfg(windows)]
        let log_sink = super::default_log_sink();
        #[cfg(not(windows))]
        let log_sink: LogSink = Arc::new(|_, _| {});
        Self::with_backend_and_log(config, spawner, ports, log_sink)
    }

    pub fn with_backend_and_log(
        config: LlamaConfig,
        spawner: Arc<dyn ProcessSpawner>,
        ports: Arc<dyn PortProcesses>,
        log_sink: LogSink,
    ) -> Self {
        Self::with_backend_and_clock_inner(config, spawner, ports, log_sink, Arc::new(SystemClock))
    }

    #[cfg(test)]
    fn with_backend_and_clock(
        config: LlamaConfig,
        spawner: Arc<dyn ProcessSpawner>,
        ports: Arc<dyn PortProcesses>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        let log_sink: LogSink = Arc::new(|_, _| {});
        Self::with_backend_and_clock_inner(config, spawner, ports, log_sink, clock)
    }

    fn with_backend_and_clock_inner(
        config: LlamaConfig,
        spawner: Arc<dyn ProcessSpawner>,
        ports: Arc<dyn PortProcesses>,
        log_sink: LogSink,
        clock: Arc<dyn Clock>,
    ) -> Self {
        let now = clock.now();
        Self {
            inner: Arc::new(ServerInner {
                config,
                spawner,
                ports,
                log_sink,
                clock,
                start_lock: Mutex::new(()),
                state: Mutex::new(RuntimeState {
                    child: None,
                    port: 0,
                    api_key: Secret::default(),
                    last_activity: now,
                    active_requests: 0,
                    waiting_for_active: false,
                    #[cfg(test)]
                    waiting_for_deadline: false,
                    #[cfg(test)]
                    idle_checks: 0,
                    last_error: None,
                    shutdown: false,
                    watching: false,
                }),
                idle_cv: Condvar::new(),
                #[cfg(test)]
                idle_probe_cv: Condvar::new(),
                idle_thread: Mutex::new(None),
                stopping: AtomicUsize::new(0),
            }),
        }
    }

    #[cfg(test)]
    fn poke_idle_watcher(&self) {
        let _g = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        self.inner.idle_cv.notify_all();
    }

    #[cfg(test)]
    fn wait_idle_state(&self, pred: impl Fn(&RuntimeState) -> bool) -> u64 {
        // Generous: a loaded machine may not run the watcher for seconds.
        let deadline = Instant::now() + Duration::from_secs(60);
        let mut g = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        while !pred(&g) {
            let remaining = deadline.saturating_duration_since(Instant::now());
            assert!(!remaining.is_zero(), "timed out waiting for idle_watcher state");
            g = self.inner.idle_probe_cv.wait_timeout(g, remaining).unwrap_or_else(|e| e.into_inner()).0;
        }
        g.idle_checks
    }

    pub fn endpoint(&self) -> Option<String> {
        let g = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        (g.child.is_some() && g.port != 0).then(|| format!("http://127.0.0.1:{}", g.port))
    }

    pub fn port(&self) -> u16 {
        let g = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if g.child.is_some() {
            g.port
        } else {
            0
        }
    }

    /// In-memory launch credential. Never persisted or logged.
    pub fn api_key(&self) -> String {
        self.inner.state.lock().unwrap_or_else(|e| e.into_inner()).api_key.expose().to_string()
    }

    pub fn unavailable_reason(&self) -> String {
        let g = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        g.last_error.clone().unwrap_or_else(|| echo_core::i18n::tr("The built-in model is not running").to_string())
    }

    pub fn is_running(&self) -> bool {
        let (port, key) = {
            let mut g = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            let Some(child) = g.child.as_mut() else {
                return false;
            };
            if !matches!(child.try_wait(), Ok(None)) || g.port == 0 {
                return false;
            }
            (g.port, g.api_key.clone())
        };
        check_health(port, key.expose(), self.inner.config.health_request_timeout, &CancelToken::new())
    }

    pub fn start(&self) -> Result<(), LlamaError> {
        self.start_with_cancel(&CancelToken::new())
    }

    pub fn start_with_cancel(&self, cancel: &CancelToken) -> Result<(), LlamaError> {
        ensure_running_inner(&self.inner, cancel)
    }

    /// Ensures the server is running and returns a lease guarding it from idle shutdown
    /// while the caller executes a request.
    pub fn acquire(&self, cancel: &CancelToken) -> Result<LlamaLease<'_>, LlamaError> {
        acquire_lease(&self.inner, cancel)
    }

    /// Stops the server. A start-up in progress on another thread is abandoned, not waited out.
    pub fn stop(&self) -> Result<(), LlamaError> {
        self.inner.stopping.fetch_add(1, Atomic::SeqCst);
        let result = self.stop_now();
        self.inner.stopping.fetch_sub(1, Atomic::SeqCst);
        result
    }

    fn stop_now(&self) -> Result<(), LlamaError> {
        let join = {
            let _start_guard = self.inner.start_lock.lock().unwrap_or_else(|e| e.into_inner());
            let child = {
                let mut g = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
                g.shutdown = true;
                g.port = 0;
                g.api_key = Secret::default();
                let child = g.child.take();
                self.inner.idle_cv.notify_all();
                child
            };
            let res =
                if let Some(mut c) = child { c.kill().map_err(|e| LlamaError::Io(e.to_string())) } else { Ok(()) };
            let join = self.inner.idle_thread.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Err(e) = res {
                drop(_start_guard);
                if let Some(h) = join {
                    let _ = h.join();
                }
                return Err(e);
            }
            join
        };
        // Join outside all locks so the idle thread cannot deadlock on `start_lock` or `state`.
        if let Some(h) = join {
            let _ = h.join();
        }
        Ok(())
    }
}

impl Drop for LlamaServer {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

impl Provider for LlamaServer {
    fn id(&self) -> &str {
        "local"
    }

    fn stream(&self, req: &ChatRequest, cancel: CancelToken) -> Receiver<ChatEvent> {
        let (tx, rx) = channel();
        let inner = self.inner.clone();
        let mut req = req.clone();
        if req.model.trim().is_empty() {
            req.model = LOCAL_MODEL_ID.to_string();
        }
        let tx_worker = tx.clone();
        let spawned = thread::Builder::new().name("echo-llama-stream".into()).spawn(move || {
            stream_with_recovery(&inner, &req, &cancel, &tx_worker);
        });
        if spawned.is_err() {
            let _ = tx.send(StreamEvent::Error(HttpError::Network("failed to spawn request thread".into())));
        }
        rx
    }

    fn list_models(&self) -> Result<Vec<ModelInfo>, ProviderError> {
        Ok(vec![ModelInfo::new(LOCAL_MODEL_ID)])
    }
}

fn stream_with_recovery(
    inner: &Arc<ServerInner>,
    req: &ChatRequest,
    cancel: &CancelToken,
    tx: &std::sync::mpsc::Sender<ChatEvent>,
) {
    let max_tries = inner.config.max_restarts;
    for attempt in 0..=max_tries {
        if attempt > 0 {
            let delay = backoff_delay(inner.config.restart_backoff, attempt - 1);
            if !sleep_or_cancel(inner, delay, cancel) {
                let _ = tx.send(StreamEvent::Error(HttpError::Cancelled));
                return;
            }
        }
        let lease = match acquire_lease(inner, cancel) {
            Ok(l) => l,
            Err(e) => {
                let _ = tx.send(StreamEvent::Error(ProviderError::from(e).to_http()));
                return;
            }
        };
        let mut cfg = OpenAiConfig::custom("local", &format!("{}/v1", lease.endpoint()), lease.api_key());
        cfg.http.idle_timeout = inner.config.request_timeout;
        let provider = OpenAiProvider::new(cfg);
        let rx = provider.stream(req, cancel.clone());
        let mut sent_any = false;
        let mut retry_after_crash = false;
        while let Ok(ev) = rx.recv() {
            if let StreamEvent::Error(ref err) = ev {
                if !sent_any && !cancel.is_cancelled() && attempt < max_tries && is_crash_recoverable(inner, err) {
                    retry_after_crash = true;
                    break;
                }
            }
            if matches!(ev, StreamEvent::Delta(_) | StreamEvent::ToolCall { .. }) {
                sent_any = true;
            }
            let terminal = ev.is_terminal();
            if tx.send(ev).is_err() || terminal {
                return;
            }
        }
        if !retry_after_crash {
            if !sent_any {
                let _ = tx.send(StreamEvent::Error(HttpError::Network("local stream closed unexpectedly".into())));
            }
            return;
        }
        drop(lease);
        reap_dead_child(inner);
    }
}

fn is_crash_recoverable(inner: &ServerInner, err: &HttpError) -> bool {
    !matches!(err, HttpError::Cancelled) && !is_child_alive(inner)
}

fn is_child_alive(inner: &ServerInner) -> bool {
    let mut g = inner.state.lock().unwrap_or_else(|e| e.into_inner());
    g.child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)))
}

fn reap_dead_child(inner: &ServerInner) {
    let _start = inner.start_lock.lock().unwrap_or_else(|e| e.into_inner());
    let old = {
        let mut g = inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if g.child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None))) {
            return;
        }
        g.port = 0;
        g.api_key = Secret::default();
        g.child.take()
    };
    if let Some(mut c) = old {
        let _ = c.kill();
    }
}

fn acquire_lease<'a>(inner: &'a Arc<ServerInner>, cancel: &CancelToken) -> Result<LlamaLease<'a>, LlamaError> {
    loop {
        ensure_running_inner(inner, cancel)?;
        let mut g = inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if g.child.is_some() && !g.shutdown && g.port != 0 {
            let was_idle = g.active_requests == 0;
            g.active_requests += 1;
            g.last_activity = inner.clock.now();
            if was_idle {
                inner.idle_cv.notify_all();
            }
            return Ok(LlamaLease {
                inner,
                endpoint: format!("http://127.0.0.1:{}", g.port),
                api_key: g.api_key.clone(),
            });
        }
    }
}

fn ensure_running_inner(inner: &Arc<ServerInner>, cancel: &CancelToken) -> Result<(), LlamaError> {
    if cancel.is_cancelled() {
        return Err(LlamaError::Cancelled);
    }
    let _start_guard = inner.start_lock.lock().unwrap_or_else(|e| e.into_inner());
    if is_stopping(inner) {
        return Err(LlamaError::Cancelled);
    }

    // Fast path: reuse healthy owned process without rotating key.
    let existing = {
        let mut g = inner.state.lock().unwrap_or_else(|e| e.into_inner());
        g.shutdown = false;
        if let Some(child) = g.child.as_mut() {
            if matches!(child.try_wait(), Ok(None)) && g.port != 0 {
                Some((g.port, g.api_key.clone()))
            } else {
                None
            }
        } else {
            None
        }
    };
    if let Some((port, key)) = existing {
        if check_health(port, key.expose(), inner.config.health_request_timeout, cancel) {
            let mut g = inner.state.lock().unwrap_or_else(|e| e.into_inner());
            g.last_activity = inner.clock.now();
            ensure_idle_thread_locked(inner, &mut g);
            return Ok(());
        }
        if cancel.is_cancelled() {
            return Err(LlamaError::Cancelled);
        }
    }

    // Reap only our own unhealthy or exited child before starting a new one.
    let stale_child = {
        let mut g = inner.state.lock().unwrap_or_else(|e| e.into_inner());
        g.port = 0;
        g.api_key = Secret::default();
        g.child.take()
    };
    if let Some(mut c) = stale_child {
        let _ = c.kill();
    }

    if inner.config.binary_path.as_os_str().is_empty() {
        let msg = echo_core::i18n::tr("llama-server binary path is not configured").to_string();
        inner.state.lock().unwrap_or_else(|e| e.into_inner()).last_error = Some(msg.clone());
        return Err(LlamaError::NotConfigured(msg));
    }
    if inner.config.model_path.as_os_str().is_empty() {
        let msg = echo_core::i18n::tr("llama-server model path is not configured").to_string();
        inner.state.lock().unwrap_or_else(|e| e.into_inner()).last_error = Some(msg.clone());
        return Err(LlamaError::NotConfigured(msg));
    }

    let mut last_err: Option<LlamaError> = None;
    for attempt in 0..=inner.config.max_restarts {
        if attempt > 0 {
            let delay = backoff_delay(inner.config.restart_backoff, attempt - 1);
            echo_platform::warn!(
                "llama-server restart attempt {attempt}/{} after {:?}",
                inner.config.max_restarts,
                delay
            );
            if !sleep_or_cancel(inner, delay, cancel) {
                return Err(LlamaError::Cancelled);
            }
        }

        let port = if inner.config.port != 0 {
            match prepare_llama_port(inner.config.port, &inner.config.binary_path, inner.ports.as_ref(), cancel) {
                Ok(()) => inner.config.port,
                Err(err) => {
                    inner.state.lock().unwrap_or_else(|e| e.into_inner()).last_error = Some(err.to_string());
                    return Err(err);
                }
            }
        } else {
            pick_free_port()?
        };

        let api_key = new_local_key();
        let spec = SpawnSpec {
            binary: inner.config.binary_path.clone(),
            args: build_args(&inner.config.model_path, port, Some(&api_key), inner.config.cache_ram_mib),
            port,
            api_key: api_key.clone(),
        };

        let mut child = match inner.spawner.spawn(&spec, inner.log_sink.clone()) {
            Ok(c) => c,
            Err(e @ LlamaError::SpawnFailed(_)) => {
                inner.state.lock().unwrap_or_else(|e| e.into_inner()).last_error = Some(e.to_string());
                return Err(e);
            }
            Err(e) => {
                last_err = Some(e);
                continue;
            }
        };

        match wait_for_health(inner, child.as_mut(), port, &api_key, attempt, cancel) {
            Ok(()) => {
                let mut g = inner.state.lock().unwrap_or_else(|e| e.into_inner());
                g.child = Some(child);
                g.port = port;
                g.api_key = Secret::new(&api_key);
                g.last_activity = inner.clock.now();
                g.last_error = None;
                ensure_idle_thread_locked(inner, &mut g);
                echo_platform::info!("llama-server ready on 127.0.0.1:{port}");
                return Ok(());
            }
            Err(LlamaError::Cancelled) => {
                let _ = child.kill();
                return Err(LlamaError::Cancelled);
            }
            Err(e) => {
                let _ = child.kill();
                last_err = Some(e);
            }
        }
    }

    let err = last_err.unwrap_or(LlamaError::HealthTimeout { attempts: inner.config.max_restarts + 1 });
    inner.state.lock().unwrap_or_else(|e| e.into_inner()).last_error = Some(err.to_string());
    Err(err)
}

fn wait_for_health(
    inner: &ServerInner,
    child: &mut dyn ChildProcess,
    port: u16,
    api_key: &str,
    attempt: u32,
    cancel: &CancelToken,
) -> Result<(), LlamaError> {
    let deadline = Instant::now() + inner.config.startup_timeout;
    loop {
        if cancel.is_cancelled() || is_stopping(inner) {
            return Err(LlamaError::Cancelled);
        }
        match child.try_wait() {
            Ok(Some(code)) => {
                return Err(LlamaError::Crashed { exit_code: Some(code), attempts: attempt });
            }
            Err(e) => return Err(LlamaError::Io(e.to_string())),
            Ok(None) => {}
        }
        if check_health(port, api_key, inner.config.health_request_timeout, cancel) {
            return Ok(());
        }
        if cancel.is_cancelled() {
            return Err(LlamaError::Cancelled);
        }
        let now = Instant::now();
        if now >= deadline {
            return Err(LlamaError::HealthTimeout { attempts: attempt });
        }
        let wait = inner.config.health_poll_interval.min(deadline - now);
        if !sleep_or_cancel(inner, wait, cancel) {
            return Err(LlamaError::Cancelled);
        }
    }
}

fn check_health(port: u16, api_key: &str, timeout: Duration, cancel: &CancelToken) -> bool {
    let cfg = HttpConfig {
        connect_timeout: timeout,
        idle_timeout: timeout,
        total_timeout: Some(timeout),
        ..HttpConfig::default()
    };
    let client = HttpClient::with_token(&cfg, cancel.clone());
    let url = format!("http://127.0.0.1:{port}/health");
    let auth = (!api_key.is_empty()).then(|| format!("Bearer {api_key}"));
    let headers: Vec<(&str, &str)> = match auth.as_deref() {
        Some(v) => vec![("Authorization", v)],
        None => Vec::new(),
    };
    client.get_json::<serde_json::Value>(&url, &headers).is_ok()
}

fn backoff_delay(base: Duration, retry_index: u32) -> Duration {
    let shift = retry_index.min(4);
    base.saturating_mul(1u32 << shift)
}

fn sleep_or_cancel(inner: &ServerInner, delay: Duration, cancel: &CancelToken) -> bool {
    let deadline = Instant::now() + delay;
    let slice = Duration::from_millis(25);
    loop {
        if cancel.is_cancelled() || is_stopping(inner) {
            return false;
        }
        if inner.state.lock().unwrap_or_else(|e| e.into_inner()).shutdown {
            return false;
        }
        let now = Instant::now();
        if now >= deadline {
            return true;
        }
        thread::sleep(slice.min(deadline - now));
    }
}

fn is_stopping(inner: &ServerInner) -> bool {
    inner.stopping.load(Atomic::SeqCst) != 0
}

/// Called with `state` locked, so the watcher cannot be in the middle of deciding to leave.
fn ensure_idle_thread_locked(inner: &Arc<ServerInner>, state: &mut RuntimeState) {
    let Some(idle_timeout) = inner.config.idle_timeout.filter(|d| !d.is_zero()) else {
        return;
    };
    if state.watching {
        return;
    }
    // A watcher that has given up needs no lock any more; its handle is simply replaced.
    let mut slot = inner.idle_thread.lock().unwrap_or_else(|e| e.into_inner());
    let worker_inner = inner.clone();
    if let Ok(handle) =
        thread::Builder::new().name("echo-llama-idle".into()).spawn(move || idle_watcher(&worker_inner, idle_timeout))
    {
        *slot = Some(handle);
        state.watching = true;
    }
}

/// Sleeps on `idle_cv` until the exact idle deadline without spinning or periodic polling.
fn idle_watcher(inner: &ServerInner, idle_timeout: Duration) {
    loop {
        let wait_result = {
            let mut g = inner.state.lock().unwrap_or_else(|e| e.into_inner());
            if g.shutdown || g.child.is_none() {
                g.watching = false;
                return;
            }
            #[cfg(test)]
            {
                g.idle_checks += 1;
                g.waiting_for_deadline = false;
            }
            if g.active_requests > 0 {
                g.waiting_for_active = true;
                #[cfg(test)]
                inner.idle_probe_cv.notify_all();
                let mut g = inner.idle_cv.wait(g).unwrap_or_else(|e| e.into_inner());
                g.waiting_for_active = false;
                continue;
            }
            let deadline = g.last_activity + idle_timeout;
            let now = inner.clock.now();
            if now < deadline {
                #[cfg(test)]
                {
                    g.waiting_for_deadline = true;
                    inner.idle_probe_cv.notify_all();
                }
                let _guard = inner.idle_cv.wait_timeout(g, deadline - now).unwrap_or_else(|e| e.into_inner()).0;
                #[cfg(test)]
                {
                    let mut g = _guard;
                    g.waiting_for_deadline = false;
                }
                continue;
            }
            true
        };

        if wait_result {
            // Acquire `start_lock` outside `state` lock to preserve strict lock ordering.
            let _start_guard = inner.start_lock.lock().unwrap_or_else(|e| e.into_inner());
            let child = {
                let mut g = inner.state.lock().unwrap_or_else(|e| e.into_inner());
                if g.shutdown || g.child.is_none() {
                    g.watching = false;
                    return;
                }
                if g.active_requests > 0 || inner.clock.now() < g.last_activity + idle_timeout {
                    continue;
                }
                g.port = 0;
                g.api_key = Secret::default();
                g.watching = false;
                g.child.take()
            };
            if let Some(mut c) = child {
                echo_platform::info!("llama-server idle for {:?}, stopping", idle_timeout);
                let _ = c.kill();
            }
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llama::ProcessOwner;
    use crate::providers::Message;
    use std::collections::VecDeque;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

    /// How long a test waits for something that must happen before it fails.
    const PATIENCE: Duration = Duration::from_secs(60);

    struct FakeClock {
        base: Instant,
        offset_nanos: AtomicU64,
    }

    impl FakeClock {
        fn new() -> Self {
            Self { base: Instant::now(), offset_nanos: AtomicU64::new(0) }
        }

        fn advance(&self, delta: Duration) {
            let add = u64::try_from(delta.as_nanos()).unwrap_or(u64::MAX);
            self.offset_nanos.fetch_add(add, Ordering::SeqCst);
        }
    }

    impl Clock for FakeClock {
        fn now(&self) -> Instant {
            self.base + Duration::from_nanos(self.offset_nanos.load(Ordering::SeqCst))
        }
    }

    struct NoopPortProcesses;

    impl PortProcesses for NoopPortProcesses {
        fn listener(&self, _port: u16) -> Result<Option<ProcessOwner>, LlamaError> {
            Ok(None)
        }
        fn terminate(&self, _owner: &ProcessOwner) -> Result<(), LlamaError> {
            Ok(())
        }
    }

    #[derive(Clone)]
    enum FakeBehavior {
        Healthy { require_auth: bool },
        CrashImmediately(i32),
        CrashOnChat,
        UnhealthyTimeout,
        SpawnFailed(String),
    }

    struct FakeHarness {
        spawns: Arc<AtomicU32>,
        kills: Arc<AtomicU32>,
        kills_notify: Arc<(Mutex<u32>, Condvar)>,
        requests: Arc<Mutex<Vec<String>>>,
        behaviors: Arc<Mutex<VecDeque<FakeBehavior>>>,
        force_unhealthy: Arc<AtomicBool>,
        last_key: Arc<Mutex<String>>,
    }

    impl FakeHarness {
        fn new(behaviors: Vec<FakeBehavior>) -> Self {
            Self {
                spawns: Arc::new(AtomicU32::new(0)),
                kills: Arc::new(AtomicU32::new(0)),
                kills_notify: Arc::new((Mutex::new(0), Condvar::new())),
                requests: Arc::new(Mutex::new(Vec::new())),
                behaviors: Arc::new(Mutex::new(behaviors.into())),
                force_unhealthy: Arc::new(AtomicBool::new(false)),
                last_key: Arc::new(Mutex::new(String::new())),
            }
        }

        fn spawner(&self) -> Arc<dyn ProcessSpawner> {
            Arc::new(FakeSpawner {
                spawns: self.spawns.clone(),
                kills: self.kills.clone(),
                kills_notify: self.kills_notify.clone(),
                requests: self.requests.clone(),
                behaviors: self.behaviors.clone(),
                force_unhealthy: self.force_unhealthy.clone(),
                last_key: self.last_key.clone(),
            })
        }

        fn wait_for_kills(&self, target: u32) {
            let deadline = Instant::now() + PATIENCE;
            let (lock, cv) = &*self.kills_notify;
            let mut count = lock.lock().unwrap();
            while *count < target {
                let remaining = deadline.saturating_duration_since(Instant::now());
                assert!(!remaining.is_zero(), "timed out waiting for {target} kills (got {})", *count);
                count = cv.wait_timeout(count, remaining).unwrap().0;
            }
        }
    }

    struct FakeSpawner {
        spawns: Arc<AtomicU32>,
        kills: Arc<AtomicU32>,
        kills_notify: Arc<(Mutex<u32>, Condvar)>,
        requests: Arc<Mutex<Vec<String>>>,
        behaviors: Arc<Mutex<VecDeque<FakeBehavior>>>,
        force_unhealthy: Arc<AtomicBool>,
        last_key: Arc<Mutex<String>>,
    }

    impl ProcessSpawner for FakeSpawner {
        fn spawn(&self, spec: &SpawnSpec, log_sink: LogSink) -> Result<Box<dyn ChildProcess>, LlamaError> {
            let id = self.spawns.fetch_add(1, Ordering::SeqCst) + 1;
            *self.last_key.lock().unwrap() = spec.api_key.clone();
            log_sink(super::super::LogStream::Stdout, &format!("spawned fake pid={id} port={}", spec.port));

            let behavior =
                self.behaviors.lock().unwrap().pop_front().unwrap_or(FakeBehavior::Healthy { require_auth: true });

            match behavior {
                FakeBehavior::SpawnFailed(msg) => Err(LlamaError::SpawnFailed(msg)),
                FakeBehavior::CrashImmediately(code) => Ok(Box::new(FakeChild {
                    pid: 1000 + id,
                    exit_code: Arc::new(Mutex::new(Some(code))),
                    stop_flag: Arc::new(AtomicBool::new(true)),
                    join: None,
                    kills: self.kills.clone(),
                    kills_notify: self.kills_notify.clone(),
                })),
                FakeBehavior::UnhealthyTimeout => Ok(Box::new(FakeChild {
                    pid: 1000 + id,
                    exit_code: Arc::new(Mutex::new(None)),
                    stop_flag: Arc::new(AtomicBool::new(false)),
                    join: None,
                    kills: self.kills.clone(),
                    kills_notify: self.kills_notify.clone(),
                })),
                FakeBehavior::Healthy { require_auth } => spawn_fake_http_child(
                    id,
                    spec,
                    require_auth,
                    false,
                    &self.requests,
                    &self.force_unhealthy,
                    &self.kills,
                    &self.kills_notify,
                ),
                FakeBehavior::CrashOnChat => spawn_fake_http_child(
                    id,
                    spec,
                    true,
                    true,
                    &self.requests,
                    &self.force_unhealthy,
                    &self.kills,
                    &self.kills_notify,
                ),
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_fake_http_child(
        id: u32,
        spec: &SpawnSpec,
        require_auth: bool,
        crash_on_chat: bool,
        requests: &Arc<Mutex<Vec<String>>>,
        force_unhealthy: &Arc<AtomicBool>,
        kills: &Arc<AtomicU32>,
        kills_notify: &Arc<(Mutex<u32>, Condvar)>,
    ) -> Result<Box<dyn ChildProcess>, LlamaError> {
        let listener =
            TcpListener::bind(("127.0.0.1", spec.port)).map_err(|e| LlamaError::SpawnFailed(e.to_string()))?;
        let _ = listener.set_nonblocking(true);
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_worker = stop_flag.clone();
        let exit_code = Arc::new(Mutex::new(None));
        let exit_worker = exit_code.clone();
        let expected_key = spec.api_key.clone();
        let requests = requests.clone();
        let force_unhealthy = force_unhealthy.clone();
        let join = thread::spawn(move || {
            while !stop_worker.load(Ordering::SeqCst) {
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        let _ = stream.set_nonblocking(false);
                        if handle_fake_http(
                            &mut stream,
                            &expected_key,
                            require_auth,
                            crash_on_chat,
                            &force_unhealthy,
                            &requests,
                        ) {
                            *exit_worker.lock().unwrap() = Some(1);
                            stop_worker.store(true, Ordering::SeqCst);
                            drop(stream);
                            break;
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(_) => break,
                }
            }
        });
        Ok(Box::new(FakeChild {
            pid: 1000 + id,
            exit_code,
            stop_flag,
            join: Some(join),
            kills: kills.clone(),
            kills_notify: kills_notify.clone(),
        }))
    }

    struct FakeChild {
        pid: u32,
        exit_code: Arc<Mutex<Option<i32>>>,
        stop_flag: Arc<AtomicBool>,
        join: Option<JoinHandle<()>>,
        kills: Arc<AtomicU32>,
        kills_notify: Arc<(Mutex<u32>, Condvar)>,
    }

    impl ChildProcess for FakeChild {
        fn pid(&self) -> u32 {
            self.pid
        }
        fn try_wait(&mut self) -> std::io::Result<Option<i32>> {
            Ok(*self.exit_code.lock().unwrap())
        }
        fn kill(&mut self) -> std::io::Result<()> {
            let first_stop = !self.stop_flag.swap(true, Ordering::SeqCst);
            if let Some(j) = self.join.take() {
                let _ = j.join();
            }
            let mut ec = self.exit_code.lock().unwrap();
            if ec.is_none() {
                *ec = Some(1);
            }
            drop(ec);
            if first_stop {
                self.kills.fetch_add(1, Ordering::SeqCst);
                let (lock, cv) = &*self.kills_notify;
                let mut count = lock.lock().unwrap();
                *count += 1;
                cv.notify_all();
            }
            Ok(())
        }
    }

    impl Drop for FakeChild {
        fn drop(&mut self) {
            let _ = self.kill();
        }
    }

    /// Returns `true` when simulating an abrupt mid-flight crash on `/v1/chat/completions`.
    fn handle_fake_http(
        stream: &mut std::net::TcpStream,
        expected_key: &str,
        require_auth: bool,
        crash_on_chat: bool,
        force_unhealthy: &AtomicBool,
        requests: &Mutex<Vec<String>>,
    ) -> bool {
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        let mut first = String::new();
        if reader.read_line(&mut first).is_err() {
            return false;
        }
        let path = first.split_whitespace().nth(1).unwrap_or("").to_string();
        let mut auth = String::new();
        let mut content_len = 0usize;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" || line == "\n" {
                break;
            }
            if let Some((k, v)) = line.split_once(':') {
                if k.trim().eq_ignore_ascii_case("authorization") {
                    auth = v.trim().to_string();
                } else if k.trim().eq_ignore_ascii_case("content-length") {
                    content_len = v.trim().parse().unwrap_or(0);
                }
            }
        }
        if content_len > 0 {
            let mut body = vec![0u8; content_len];
            let _ = reader.read_exact(&mut body);
        }
        requests.lock().unwrap().push(path.clone());

        if require_auth && !expected_key.is_empty() && auth != format!("Bearer {expected_key}") {
            let _ = stream.write_all(b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            return false;
        }
        if path == "/health" {
            if force_unhealthy.load(Ordering::SeqCst) {
                let _ = stream
                    .write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}");
            } else {
                let body = br#"{"status":"ok"}"#;
                let hdr = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(hdr.as_bytes());
                let _ = stream.write_all(body);
            }
            return false;
        }
        if path == "/v1/chat/completions" {
            if crash_on_chat {
                return true;
            }
            let sse = concat!(
                "data: {\"choices\":[{\"delta\":{\"content\":\"ok\"},\"finish_reason\":\"stop\"}]}\n\n",
                "data: [DONE]\n\n"
            );
            let hdr = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                sse.len()
            );
            let _ = stream.write_all(hdr.as_bytes());
            let _ = stream.write_all(sse.as_bytes());
        }
        false
    }

    fn test_config() -> LlamaConfig {
        let mut cfg = LlamaConfig::new("llama-server.exe", "qwen.gguf");
        // The fake server answers at once when it gets to run; these bound real time, so they
        // are far above what a loaded machine needs.
        cfg.startup_timeout = PATIENCE;
        cfg.health_poll_interval = Duration::from_millis(10);
        cfg.health_request_timeout = Duration::from_secs(20);
        cfg.restart_backoff = Duration::from_millis(10);
        cfg.idle_timeout = Some(Duration::from_secs(60));
        cfg
    }

    #[test]
    fn starts_lazily_on_first_request_without_warmup_and_rotates_key() {
        let h = FakeHarness::new(vec![
            FakeBehavior::Healthy { require_auth: true },
            FakeBehavior::Healthy { require_auth: true },
        ]);
        let server = LlamaServer::with_backend(test_config(), h.spawner(), Arc::new(NoopPortProcesses));
        assert!(!server.is_running());
        assert_eq!(h.spawns.load(Ordering::SeqCst), 0);

        let req = ChatRequest { messages: vec![Message::user("hi")], ..Default::default() };
        let resp = server.complete(&req, CancelToken::new()).unwrap();
        assert_eq!(resp.text, "ok");
        assert!(server.is_running());
        assert_eq!(h.spawns.load(Ordering::SeqCst), 1);

        // Second request reuses existing process; no warmup call was ever sent.
        let _ = server.complete(&req, CancelToken::new()).unwrap();
        assert_eq!(h.spawns.load(Ordering::SeqCst), 1);
        let reqs = h.requests.lock().unwrap().clone();
        assert_eq!(reqs.iter().filter(|p| *p == "/v1/chat/completions").count(), 2);

        let first_key = server.api_key();
        assert!(!first_key.is_empty());
        server.stop().unwrap();
        assert!(!server.is_running());

        server.start().unwrap();
        let second_key = server.api_key();
        assert!(!second_key.is_empty());
        assert_ne!(first_key, second_key);
    }

    #[test]
    fn does_not_adopt_foreign_server() {
        let foreign = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = foreign.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_srv = stop.clone();
        let _ = foreign.set_nonblocking(true);
        let handle = thread::spawn(move || {
            while !stop_srv.load(Ordering::SeqCst) {
                match foreign.accept() {
                    Ok((mut s, _)) => {
                        let _ = s.set_nonblocking(false);
                        let _ = s.set_read_timeout(Some(PATIENCE));
                        {
                            let mut reader = BufReader::new(&s);
                            loop {
                                let mut line = String::new();
                                if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" || line == "\n" {
                                    break;
                                }
                            }
                        }
                        let _ = s.write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
                        );
                        let _ = s.flush();
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => thread::sleep(Duration::from_millis(5)),
                    Err(_) => break,
                }
            }
        });

        struct ForeignPort(u16);
        impl PortProcesses for ForeignPort {
            fn listener(&self, port: u16) -> Result<Option<ProcessOwner>, LlamaError> {
                if port == self.0 {
                    Ok(Some(ProcessOwner {
                        pid: 9999,
                        path: PathBuf::from(r"C:\other\other.exe"),
                        parent_alive: true,
                        created: 1,
                    }))
                } else {
                    Ok(None)
                }
            }
            fn terminate(&self, _owner: &ProcessOwner) -> Result<(), LlamaError> {
                panic!("foreign server must never be terminated");
            }
        }

        let mut cfg = test_config();
        cfg.port = port;
        let h = FakeHarness::new(vec![]);
        let server = LlamaServer::with_backend(cfg, h.spawner(), Arc::new(ForeignPort(port)));
        let err = server.start().unwrap_err();
        assert!(matches!(err, LlamaError::PortInUse { port: p, .. } if p == port));
        assert_eq!(h.spawns.load(Ordering::SeqCst), 0);
        server.stop().unwrap();

        // Foreign server still answers.
        assert!(check_health(port, "", PATIENCE, &CancelToken::new()));
        stop.store(true, Ordering::SeqCst);
        let _ = handle.join();
    }

    #[test]
    fn restarts_only_owned_unhealthy_process() {
        let h = FakeHarness::new(vec![
            FakeBehavior::Healthy { require_auth: true },
            FakeBehavior::Healthy { require_auth: true },
        ]);
        let server = LlamaServer::with_backend(test_config(), h.spawner(), Arc::new(NoopPortProcesses));
        server.start().unwrap();
        let first_key = server.api_key();
        assert!(server.is_running());

        h.force_unhealthy.store(true, Ordering::SeqCst);
        assert!(!server.is_running());
        h.force_unhealthy.store(false, Ordering::SeqCst);

        // Simulate owned process failing health (e.g. rotated credential on fake server).
        {
            let mut g = server.inner.state.lock().unwrap();
            g.api_key = Secret::new("stale-wrong-key");
        }
        server.start().unwrap();
        assert_eq!(h.spawns.load(Ordering::SeqCst), 2);
        assert_eq!(h.kills.load(Ordering::SeqCst), 1);
        assert_ne!(first_key, server.api_key());
    }

    #[test]
    fn stops_after_idle_timeout_and_restarts_on_next_request() {
        let clock = Arc::new(FakeClock::new());
        let h = FakeHarness::new(vec![
            FakeBehavior::Healthy { require_auth: true },
            FakeBehavior::Healthy { require_auth: true },
        ]);
        let mut cfg = test_config();
        cfg.idle_timeout = Some(Duration::from_secs(300));
        let server = LlamaServer::with_backend_and_clock(cfg, h.spawner(), Arc::new(NoopPortProcesses), clock.clone());

        server.start().unwrap();
        assert!(server.is_running());
        server.wait_idle_state(|g| g.waiting_for_deadline);

        clock.advance(Duration::from_secs(300));
        server.poke_idle_watcher();
        h.wait_for_kills(1);
        assert!(!server.is_running());
        assert_eq!(h.kills.load(Ordering::SeqCst), 1);

        // Next request lazily starts a fresh process.
        let req = ChatRequest { messages: vec![Message::user("again")], ..Default::default() };
        let resp = server.complete(&req, CancelToken::new()).unwrap();
        assert_eq!(resp.text, "ok");
        assert_eq!(h.spawns.load(Ordering::SeqCst), 2);

        // The fresh process is watched too, however soon after the last one it came.
        server.wait_idle_state(|g| g.waiting_for_deadline);
        clock.advance(Duration::from_secs(300));
        server.poke_idle_watcher();
        h.wait_for_kills(2);
        assert!(!server.is_running());
    }

    #[test]
    fn stop_abandons_a_start_up_in_progress() {
        let h = FakeHarness::new(vec![FakeBehavior::UnhealthyTimeout]);
        let mut cfg = test_config();
        cfg.health_request_timeout = Duration::from_millis(20);
        cfg.max_restarts = 0;
        let server = LlamaServer::with_backend(cfg, h.spawner(), Arc::new(NoopPortProcesses));
        thread::scope(|s| {
            let start = s.spawn(|| server.start());
            let deadline = Instant::now() + PATIENCE;
            while h.spawns.load(Ordering::SeqCst) == 0 {
                assert!(Instant::now() < deadline, "the server was never spawned");
                thread::sleep(Duration::from_millis(5));
            }
            server.stop().unwrap();
            // Waiting the start-up out would end it as a health timeout instead.
            assert!(matches!(start.join().unwrap(), Err(LlamaError::Cancelled)));
        });
        assert_eq!(h.kills.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn restarts_on_crash_with_backoff_at_most_3_tries() {
        // 3 crashes then success on the 3rd restart attempt (4 spawns total).
        let h = FakeHarness::new(vec![
            FakeBehavior::CrashImmediately(1),
            FakeBehavior::CrashImmediately(2),
            FakeBehavior::CrashImmediately(3),
            FakeBehavior::Healthy { require_auth: true },
        ]);
        let server = LlamaServer::with_backend(test_config(), h.spawner(), Arc::new(NoopPortProcesses));
        server.start().unwrap();
        assert_eq!(h.spawns.load(Ordering::SeqCst), 4);
        assert!(server.is_running());
        server.stop().unwrap();

        // 4 crashes exceed MAX_RESTARTS (3): fails cleanly and records safe unavailable_reason.
        let h_fail = FakeHarness::new(vec![
            FakeBehavior::CrashImmediately(1),
            FakeBehavior::CrashImmediately(1),
            FakeBehavior::CrashImmediately(1),
            FakeBehavior::CrashImmediately(1),
        ]);
        let server_fail = LlamaServer::with_backend(test_config(), h_fail.spawner(), Arc::new(NoopPortProcesses));
        let err = server_fail.start().unwrap_err();
        assert!(matches!(err, LlamaError::Crashed { attempts: 3, .. }));
        assert_eq!(h_fail.spawns.load(Ordering::SeqCst), 4);
        assert!(!server_fail.is_running());
        let reason = server_fail.unavailable_reason();
        assert!(!reason.is_empty());
        let key = h_fail.last_key.lock().unwrap().clone();
        assert!(!reason.contains(&key));
    }

    #[test]
    fn idle_timer_does_not_stop_while_lease_is_active() {
        let clock = Arc::new(FakeClock::new());
        let h = FakeHarness::new(vec![FakeBehavior::Healthy { require_auth: true }]);
        let mut cfg = test_config();
        cfg.idle_timeout = Some(Duration::from_secs(300));
        let server = LlamaServer::with_backend_and_clock(cfg, h.spawner(), Arc::new(NoopPortProcesses), clock.clone());

        let lease = server.acquire(&CancelToken::new()).unwrap();
        let checks = server.wait_idle_state(|g| g.waiting_for_active);

        clock.advance(Duration::from_secs(600));
        server.poke_idle_watcher();
        server.wait_idle_state(|g| g.waiting_for_active && g.idle_checks > checks);
        assert!(server.is_running());
        assert_eq!(h.kills.load(Ordering::SeqCst), 0);

        drop(lease);
        let checks = server.wait_idle_state(|g| g.waiting_for_deadline);
        assert!(server.is_running());
        assert_eq!(h.kills.load(Ordering::SeqCst), 0);

        clock.advance(Duration::from_secs(299));
        server.poke_idle_watcher();
        server.wait_idle_state(|g| g.waiting_for_deadline && g.idle_checks > checks);
        assert!(server.is_running());
        assert_eq!(h.kills.load(Ordering::SeqCst), 0);

        clock.advance(Duration::from_secs(1));
        server.poke_idle_watcher();
        h.wait_for_kills(1);
        assert!(!server.is_running());
        assert_eq!(h.kills.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn stream_recovers_after_mid_flight_crash() {
        let h = FakeHarness::new(vec![FakeBehavior::CrashOnChat, FakeBehavior::Healthy { require_auth: true }]);
        let server = LlamaServer::with_backend(test_config(), h.spawner(), Arc::new(NoopPortProcesses));
        let req = ChatRequest { messages: vec![Message::user("hi")], ..Default::default() };
        let resp = server.complete(&req, CancelToken::new()).unwrap();
        assert_eq!(resp.text, "ok");
        assert_eq!(h.spawns.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn logs_are_captured_without_leaking_api_key() {
        let h = FakeHarness::new(vec![FakeBehavior::Healthy { require_auth: true }]);
        let logs = Arc::new(Mutex::new(Vec::<String>::new()));
        let logs_sink = logs.clone();
        let sink: LogSink = Arc::new(move |_, line| logs_sink.lock().unwrap().push(line.to_string()));
        let server = LlamaServer::with_backend_and_log(test_config(), h.spawner(), Arc::new(NoopPortProcesses), sink);
        server.start().unwrap();
        let key = server.api_key();
        let captured = logs.lock().unwrap();
        assert!(!captured.is_empty());
        assert!(captured.iter().all(|l| !l.contains(&key)));
    }

    #[test]
    fn health_timeout_retries_and_kills_hung_children() {
        let h = FakeHarness::new(vec![FakeBehavior::UnhealthyTimeout, FakeBehavior::UnhealthyTimeout]);
        let mut cfg = test_config();
        cfg.max_restarts = 1;
        cfg.startup_timeout = Duration::from_millis(30);
        cfg.health_poll_interval = Duration::from_millis(10);
        cfg.health_request_timeout = Duration::from_millis(20);
        cfg.restart_backoff = Duration::from_millis(5);

        let server = LlamaServer::with_backend(cfg, h.spawner(), Arc::new(NoopPortProcesses));
        let err = server.start().unwrap_err();
        assert!(matches!(err, LlamaError::HealthTimeout { attempts: 1 }));
        assert_eq!(h.spawns.load(Ordering::SeqCst), 2);
        assert_eq!(h.kills.load(Ordering::SeqCst), 2);
        assert!(!server.is_running());

        let reason = server.unavailable_reason();
        assert!(!reason.is_empty());
        let key = h.last_key.lock().unwrap().clone();
        assert!(!reason.contains(&key));
    }

    #[test]
    fn spawn_failed_does_not_retry() {
        let msg = "missing vc runtime".to_string();
        let h = FakeHarness::new(vec![
            FakeBehavior::SpawnFailed(msg.clone()),
            FakeBehavior::Healthy { require_auth: true },
        ]);
        let server = LlamaServer::with_backend(test_config(), h.spawner(), Arc::new(NoopPortProcesses));
        let err = server.start().unwrap_err();
        assert_eq!(err, LlamaError::SpawnFailed(msg.clone()));
        assert_eq!(h.spawns.load(Ordering::SeqCst), 1);
        assert_eq!(server.unavailable_reason(), msg);
    }
}
