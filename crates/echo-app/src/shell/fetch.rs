//! Background downloader for speech engines, built-in llama model, Piper, TTS voices and Ollama
//! pulls. `downloads` keeps the handles for the whole life of the app.

use std::ffi::OsStr;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use super::services;
use echo_brain::{
    download::HttpTransport,
    http::{CancelToken, HttpError},
    llama::{
        find_llama_server, find_router_model, llama_archives, llama_version, ROUTER_MODEL_Q3, ROUTER_MODEL_Q4,
        ROUTER_MODEL_Q4_BYTES, ROUTER_MODEL_Q4_SHA256, ROUTER_MODEL_Q4_URL,
    },
    providers::ollama::{OllamaProvider, PullProgress},
};
use echo_core::{
    download::{self, Asset, DownloadError, Phase, Transport},
    i18n::{tr, tr_args},
    settings::Settings,
    settings_form::format_bytes_auto,
};
use echo_platform::uiloop::{self, Event};
use echo_voice::{
    stt::choice::{cli_archive, find_cli_and_model, has_nvidia_gpu, stt_model_info, EngineKind},
    tts::voices::{piper_archive, voice_download_info, VoicePaths},
};

pub(crate) fn get_bytes(url: &str, max_bytes: u64, cancel: &CancelToken) -> Result<Vec<u8>, String> {
    let transport = HttpTransport::new(cancel.clone());
    let resp = transport.get(url, 0)?;
    if !(200..300).contains(&resp.status) {
        return Err(format!("HTTP {}", resp.status));
    }
    let mut out = Vec::new();
    let mut limited = resp.body.take(max_bytes.saturating_add(1));
    limited.read_to_end(&mut out).map_err(|e| format!("read error: {e}"))?;
    if out.len() as u64 > max_bytes {
        return Err(format!("response exceeds {max_bytes} bytes"));
    }
    Ok(out)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Program,
    Model,
    LlamaServer,
    LlamaRuntime,
    LlamaModel,
    Piper,
    VoiceConfig,
    VoiceModel,
    OllamaModel,
}

impl Item {
    pub fn label(self) -> &'static str {
        match self {
            Self::Program => tr("Speech engine"),
            Self::Model => tr("Recognition model"),
            Self::LlamaServer => tr("Built-in engine"),
            Self::LlamaRuntime => tr("CUDA runtime"),
            Self::LlamaModel => tr("Built-in model (Qwen 1.5B)"),
            Self::Piper => tr("Piper voice synthesizer"),
            Self::VoiceConfig => tr("Voice configuration"),
            Self::VoiceModel => tr("Echo voice model"),
            Self::OllamaModel => tr("Ollama model"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    Downloading,
    /// The network is away; the worker tries again by itself.
    Waiting,
    Verifying,
    Unpacking,
    Done,
    Cancelled,
    Failed(String),
}

impl Status {
    pub fn is_active(&self) -> bool {
        matches!(self, Self::Downloading | Self::Waiting | Self::Verifying | Self::Unpacking)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct State {
    pub item: Item,
    /// 1-based position of the item among `count`.
    pub index: usize,
    pub count: usize,
    pub done: u64,
    pub total: u64,
    pub status: Status,
}

#[derive(Clone, Debug, PartialEq)]
pub struct StateDisplay {
    pub title: String,
    pub detail: String,
    pub ratio: Option<f32>,
}

pub fn describe_state(state: &State) -> StateDisplay {
    let item = state.item.label();
    let title = if state.count > 1 { format!("{item} ({}/{})", state.index, state.count) } else { item.to_string() };
    let ratio = (state.total > 0).then(|| (state.done as f32 / state.total as f32).clamp(0.0, 1.0));
    let detail = match &state.status {
        Status::Downloading if state.total > 0 => {
            format!("{} / {}", format_bytes_auto(state.done), format_bytes_auto(state.total))
        }
        Status::Downloading if state.done > 0 => format_bytes_auto(state.done),
        Status::Downloading => String::new(),
        Status::Waiting => tr("No connection, Echo will try again").into(),
        Status::Verifying => tr("Checking the file…").into(),
        Status::Unpacking => tr("Unpacking…").into(),
        Status::Done => tr("Done").into(),
        Status::Cancelled => tr("Download cancelled").into(),
        Status::Failed(e) => tr_args("Download failed: {err}", &[("err", e)]),
    };
    StateDisplay { title, detail, ratio }
}

/// A handle to one running download. Dropping it changes nothing: only `cancel` stops it.
#[derive(Clone)]
pub struct Fetch {
    state: Arc<Mutex<State>>,
    cancel: CancelToken,
    worker: Arc<Mutex<Option<JoinHandle<()>>>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Unpack {
    Stt { voice: PathBuf, marker: &'static str },
    Llama { archives: Vec<PathBuf>, dest: PathBuf, gpu: bool },
    Piper { dest: PathBuf },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Job {
    pub item: Item,
    pub asset: Asset,
    pub dir: PathBuf,
    pub unpack: Option<Unpack>,
}

pub(crate) fn stt_jobs(voice: &Path, engine: &str, has_gpu: bool, path_env: Option<&OsStr>) -> Vec<Job> {
    let info = stt_model_info(engine);
    let (cli, model) = find_cli_and_model(&voice.join("models"), info, path_env);
    let mut out = Vec::new();
    if cli.is_none() {
        let kind = EngineKind::from_id(engine).unwrap_or(EngineKind::Parakeet);
        let zip = cli_archive(kind, has_gpu);
        out.push(Job {
            item: Item::Program,
            asset: Asset { url: zip.url.into(), file: zip.file.into(), bytes: zip.bytes, sha256: zip.sha256 },
            dir: voice.join("downloads"),
            unpack: Some(Unpack::Stt { voice: voice.to_path_buf(), marker: info.cli }),
        });
    }
    if model.is_none() {
        out.push(Job {
            item: Item::Model,
            asset: Asset { url: info.url.into(), file: info.file.into(), bytes: info.bytes, sha256: info.sha256 },
            dir: voice.join("models"),
            unpack: None,
        });
    }
    out
}

/// The server program and the model of the built-in model, as far as they are on disk. Files
/// copied by hand into the data folder (no version marker, any Qwen file) count too.
pub(crate) fn local_files(data: &Path, voice: Option<&Path>, has_gpu: bool) -> (Option<PathBuf>, Option<PathBuf>) {
    let exe = data.join("bin").join("llama").join("llama-server.exe");
    let server = find_llama_server(data, voice, has_gpu)
        .or_else(|| (exe.is_file() && !exe.with_file_name("llama.version").is_file()).then_some(exe));
    let model = find_router_model(data, voice).or_else(|| {
        [ROUTER_MODEL_Q4, ROUTER_MODEL_Q3].into_iter().map(|f| data.join("models").join(f)).find(|p| p.is_file())
    });
    (server, model)
}

pub(crate) fn local_jobs(data: &Path, voice: Option<&Path>, has_gpu: bool) -> Vec<Job> {
    let mut out = Vec::new();
    let (server, model) = local_files(data, voice, has_gpu);
    if server.is_none() {
        let dl_dir = data.join("downloads").join("llama");
        let dest = data.join("bin").join("llama");
        let archives = llama_archives(has_gpu);
        let paths: Vec<PathBuf> = archives.iter().map(|a| dl_dir.join(a.file)).collect();
        let last = archives.len().saturating_sub(1);
        for (i, arch) in archives.iter().enumerate() {
            out.push(Job {
                item: if i == 0 { Item::LlamaServer } else { Item::LlamaRuntime },
                asset: Asset { url: arch.url.into(), file: arch.file.into(), bytes: 0, sha256: arch.sha256 },
                dir: dl_dir.clone(),
                unpack: (i == last).then(|| Unpack::Llama {
                    archives: paths.clone(),
                    dest: dest.clone(),
                    gpu: has_gpu,
                }),
            });
        }
    }
    if model.is_none() {
        out.push(Job {
            item: Item::LlamaModel,
            asset: Asset {
                url: ROUTER_MODEL_Q4_URL.into(),
                file: ROUTER_MODEL_Q4.into(),
                bytes: ROUTER_MODEL_Q4_BYTES,
                sha256: ROUTER_MODEL_Q4_SHA256,
            },
            dir: data.join("models"),
            unpack: None,
        });
    }
    out
}

fn has_voice_file(data: &Path, voice: &Path, file: &str) -> bool {
    [voice.join("models"), voice.to_path_buf(), data.join("models")].into_iter().any(|dir| dir.join(file).is_file())
}

pub(crate) fn tts_jobs(
    data: &Path,
    voice: &Path,
    voice_id: &str,
    piper_path: &str,
    path_env: Option<&OsStr>,
) -> Vec<Job> {
    let mut out = Vec::new();
    let voice_str = voice.to_string_lossy();
    let paths = VoicePaths { data_dir: data.to_path_buf(), voice_dir: &voice_str, piper_path, path_env };
    if paths.find_piper().is_err() {
        let arch = piper_archive();
        out.push(Job {
            item: Item::Piper,
            asset: Asset { url: arch.url.into(), file: arch.file.into(), bytes: arch.bytes, sha256: arch.sha256 },
            dir: voice.join("downloads"),
            unpack: Some(Unpack::Piper { dest: voice.join("piper") }),
        });
    }
    if let Some(spec) = voice_download_info(voice_id) {
        let json_file = format!("{}.onnx.json", spec.id);
        let onnx_file = format!("{}.onnx", spec.id);
        let models_dir = voice.join("models");
        if !has_voice_file(data, voice, &json_file) {
            out.push(Job {
                item: Item::VoiceConfig,
                asset: Asset { url: spec.json_url, file: json_file, bytes: spec.json_bytes, sha256: spec.json_sha256 },
                dir: models_dir.clone(),
                unpack: None,
            });
        }
        if !has_voice_file(data, voice, &onnx_file) {
            out.push(Job {
                item: Item::VoiceModel,
                asset: Asset { url: spec.onnx_url, file: onnx_file, bytes: spec.onnx_bytes, sha256: spec.onnx_sha256 },
                dir: models_dir,
                unpack: None,
            });
        }
    }
    out
}

fn extract_zip(archive: &Path, staging: &Path, cancel: &CancelToken) -> Result<(), String> {
    #[cfg(windows)]
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x4000;
    let root = std::env::var_os("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
    let mut cmd = std::process::Command::new(root.join("System32").join("tar.exe"));
    cmd.arg("-xf").arg(archive).arg("-C").arg(staging);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if cancel.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            return Err("cancelled".into());
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    if !status.success() {
        return Err(format!("tar: {status}"));
    }
    Ok(())
}

fn unpack(step: &Unpack, archive: &Path, staging_root: &Path, cancel: &CancelToken) -> Result<(), String> {
    let staging = match step {
        Unpack::Stt { .. } => staging_root.join("staging"),
        Unpack::Llama { .. } => staging_root.join("llama-staging"),
        Unpack::Piper { .. } => staging_root.join("piper-staging"),
    };
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).map_err(|e| e.to_string())?;

    match step {
        Unpack::Stt { voice, marker } => {
            extract_zip(archive, &staging, cancel)?;
            download::promote_tool(&staging, &voice.join("whisper"), marker).map_err(|e| e.to_string())?;
            let _ = fs::remove_dir_all(&staging);
            let _ = fs::remove_file(archive);
        }
        Unpack::Llama { archives, dest, gpu } => {
            for zip in archives {
                extract_zip(zip, &staging, cancel)?;
            }
            let mut required = vec!["llama-server-impl.dll"];
            if *gpu {
                required.extend(["cudart64_12.dll", "cublas64_12.dll"]);
            }
            download::publish_tool(
                &staging,
                dest,
                "llama-server.exe",
                &required,
                ("llama.version", llama_version(*gpu)),
            )
            .map_err(|e| e.to_string())?;
            let _ = fs::remove_dir_all(&staging);
            for zip in archives {
                let _ = fs::remove_file(zip);
            }
        }
        Unpack::Piper { dest } => {
            extract_zip(archive, &staging, cancel)?;
            download::publish_tool(&staging, dest, "piper.exe", &[], (".extracted", "complete"))
                .map_err(|e| e.to_string())?;
            let _ = fs::remove_dir_all(&staging);
            let _ = fs::remove_file(archive);
        }
    }
    Ok(())
}

impl Fetch {
    /// Runs `work` on a worker. `previous` (already cancelled) is waited for first, so two
    /// workers never write one part file.
    fn launch(
        first: State,
        previous: Option<Fetch>,
        work: impl FnOnce(&Mutex<State>, &CancelToken) + Send + 'static,
    ) -> Fetch {
        let cancel = CancelToken::new();
        let state = Arc::new(Mutex::new(first));
        let (shared, token) = (state.clone(), cancel.clone());
        let spawned = std::thread::Builder::new().name("echo-fetch".into()).spawn(move || {
            echo_platform::background::this_thread();
            if let Some(previous) = previous {
                previous.join();
            }
            work(&shared, &token);
        });
        let worker = match spawned {
            Ok(handle) => Some(handle),
            Err(e) => {
                set(&state, |s| s.status = Status::Failed(e.to_string()), ring);
                None
            }
        };
        Fetch { state, cancel, worker: Arc::new(Mutex::new(worker)) }
    }

    pub(crate) fn spawn(initial: Item, staging_root: PathBuf, jobs: Vec<Job>, previous: Option<Fetch>) -> Fetch {
        let first = State {
            item: jobs.first().map_or(initial, |j| j.item),
            index: 1,
            count: jobs.len().max(1),
            done: 0,
            total: jobs.first().map_or(0, |j| j.asset.bytes),
            status: if jobs.is_empty() { Status::Done } else { Status::Downloading },
        };
        if jobs.is_empty() && previous.is_none() {
            ring();
            let state = Arc::new(Mutex::new(first));
            return Fetch { state, cancel: CancelToken::new(), worker: Arc::default() };
        }
        Self::launch(first, previous, move |state, token| {
            let transport = HttpTransport::new(token.clone());
            run_jobs(&jobs, &staging_root, &transport, token, state, &|tries| pause(tries, token), ring);
        })
    }

    pub fn start(data: &Path, settings: &Settings, previous: Option<Fetch>) -> Fetch {
        let (voice, engine) = (services::voice_dir(data, settings), settings.stt_engine.clone());
        let first = State { item: Item::Model, index: 1, count: 1, done: 0, total: 0, status: Status::Downloading };
        // Echo starts this by itself, so looking around on the disk is left to the worker.
        Self::launch(first, previous, move |state, token| {
            let path_env = std::env::var_os("PATH");
            let jobs = stt_jobs(&voice, &engine, has_nvidia_gpu(), path_env.as_deref());
            let transport = HttpTransport::new(token.clone());
            run_jobs(&jobs, &voice.join("downloads"), &transport, token, state, &|tries| pause(tries, token), ring);
        })
    }

    pub fn start_local(data: &Path, settings: &Settings, gpu: bool, previous: Option<Fetch>) -> Fetch {
        let voice = services::voice_dir(data, settings);
        let jobs = local_jobs(data, Some(&voice), gpu);
        Self::spawn(Item::LlamaModel, data.join("downloads"), jobs, previous)
    }

    pub fn start_tts(data: &Path, settings: &Settings, previous: Option<Fetch>) -> Fetch {
        let voice = services::voice_dir(data, settings);
        let path_env = std::env::var_os("PATH");
        let jobs = tts_jobs(data, &voice, &settings.tts_voice, &settings.piper_path, path_env.as_deref());
        Self::spawn(Item::VoiceModel, voice.join("downloads"), jobs, previous)
    }

    /// Asks the Ollama server to download `model`.
    pub fn start_pull(endpoint: &str, model: &str, previous: Option<Fetch>) -> Fetch {
        let (endpoint, model) = (endpoint.to_string(), model.trim().to_string());
        let first =
            State { item: Item::OllamaModel, index: 1, count: 1, done: 0, total: 0, status: Status::Downloading };
        Self::launch(first, previous, move |state, token| run_pull(&endpoint, &model, token, state, ring))
    }

    /// The worker has not returned yet (it may still hold files open).
    pub fn is_running(&self) -> bool {
        self.worker.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|w| !w.is_finished())
    }

    fn join(&self) {
        let worker = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(worker) = worker {
            let _ = worker.join();
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancel.is_cancelled()
    }

    pub fn state(&self) -> State {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn cancel(&self) {
        self.cancel.cancel();
        if let Some(worker) = &*self.worker.lock().unwrap_or_else(|e| e.into_inner()) {
            // It may be in `pause`.
            worker.thread().unpark();
        }
        set(
            &self.state,
            |s| {
                if s.status.is_active() {
                    s.status = Status::Cancelled;
                }
            },
            ring,
        );
    }
}

/// Sleeps before try number `tries + 2`: 5 seconds, then twice as long each time, up to 5 minutes.
/// False: cancelled.
fn pause(tries: u32, cancel: &CancelToken) -> bool {
    let until = Instant::now() + Duration::from_secs((5 << tries.min(6)).min(300));
    while !cancel.is_cancelled() {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return true;
        }
        std::thread::park_timeout(left);
    }
    false
}

/// Goes away by itself: no network, a busy or restarting server.
fn passes(e: &DownloadError) -> bool {
    matches!(e, DownloadError::Network(_) | DownloadError::Status(408 | 429 | 500..=599))
}

/// Wakes the UI loop, which polls whatever shows the download.
fn ring() {
    uiloop::post(Event::DialogInput);
}

fn run_pull(endpoint: &str, model: &str, cancel: &CancelToken, state: &Mutex<State>, notify: impl Fn()) {
    let mut shown = Instant::now();
    let result = OllamaProvider::new(endpoint).pull(model, cancel.clone(), |p: &PullProgress| {
        let status = if p.status.starts_with("verifying") { Status::Verifying } else { Status::Downloading };
        // A new step or layer shows at once: after its first line Ollama may stay silent long.
        let fresh = state.lock().map_or(true, |s| s.status != status || s.total != p.total);
        if fresh || p.completed >= p.total || shown.elapsed() >= Duration::from_millis(100) {
            shown = Instant::now();
            set(
                state,
                |s| {
                    if s.status != Status::Cancelled {
                        (s.done, s.total, s.status) = (p.completed, p.total, status);
                    }
                },
                &notify,
            );
        }
    });
    let status = match result {
        Ok(()) => Status::Done,
        Err(HttpError::Cancelled) => Status::Cancelled,
        Err(_) if cancel.is_cancelled() => Status::Cancelled,
        Err(e) => {
            echo_platform::warn!("ollama pull {model}: {e}");
            // Ollama's own words, without the protocol prefix.
            Status::Failed(match e {
                HttpError::Protocol(message) => message,
                other => other.to_string(),
            })
        }
    };
    set(state, |s| s.status = status, notify);
}

fn set(state: &Mutex<State>, change: impl FnOnce(&mut State), notify: impl Fn()) {
    change(&mut state.lock().unwrap_or_else(|e| e.into_inner()));
    notify();
}

pub(crate) fn run_jobs(
    jobs: &[Job],
    staging_root: &Path,
    transport: &dyn Transport,
    cancel: &CancelToken,
    state: &Mutex<State>,
    pause: &dyn Fn(u32) -> bool,
    notify: impl Fn(),
) {
    let count = jobs.len();
    for (i, job) in jobs.iter().enumerate() {
        if cancel.is_cancelled() {
            set(state, |s| s.status = Status::Cancelled, &notify);
            return;
        }
        set(
            state,
            |s| {
                *s = State {
                    item: job.item,
                    index: i + 1,
                    count,
                    done: 0,
                    total: job.asset.bytes,
                    status: Status::Downloading,
                };
            },
            &notify,
        );
        let mut shown = Instant::now();
        let (mut tries, mut redone) = (0, false);
        let result = loop {
            let (mut from, mut moved) = (None, false);
            let result = download::download(
                &job.asset,
                &job.dir,
                transport,
                &|| cancel.is_cancelled(),
                &mut |phase, done, total| {
                    moved |= done > *from.get_or_insert(done);
                    let status = if phase == Phase::Verifying { Status::Verifying } else { Status::Downloading };
                    let fresh = state.lock().map_or(true, |s| s.status != status || (total > 0 && s.total == 0));
                    if fresh || done == total || shown.elapsed() >= Duration::from_millis(250) {
                        shown = Instant::now();
                        set(
                            state,
                            |s| {
                                s.done = done;
                                if total > 0 {
                                    s.total = total;
                                }
                                s.status = status;
                            },
                            &notify,
                        );
                    }
                },
            );
            match result {
                // A transfer that was cut off by us reports it as a network error.
                Err(_) if cancel.is_cancelled() => break Err(DownloadError::Cancelled),
                Err(e) if passes(&e) => {
                    if moved {
                        tries = 0;
                    }
                    // Once per outage: the network may be away for hours.
                    if tries == 0 {
                        echo_platform::warn!("download {}: {e}; trying again", job.asset.file);
                    }
                    set(
                        state,
                        |s| {
                            if s.status.is_active() {
                                s.status = Status::Waiting
                            }
                        },
                        &notify,
                    );
                    if !pause(tries) {
                        break Err(if cancel.is_cancelled() { DownloadError::Cancelled } else { e });
                    }
                    tries += 1;
                }
                // A part file cut by a power failure can end in rubbish; it is gone now.
                Err(DownloadError::HashMismatch) if !redone && from.is_some_and(|n| n > 0) => redone = true,
                other => break other,
            }
        };
        let result = match result {
            Ok(path) => match &job.unpack {
                Some(step) => {
                    set(state, |s| s.status = Status::Unpacking, &notify);
                    if cancel.is_cancelled() {
                        set(state, |s| s.status = Status::Cancelled, &notify);
                        return;
                    }
                    unpack(step, &path, staging_root, cancel)
                }
                None => Ok(()),
            },
            Err(DownloadError::Cancelled) => {
                set(state, |s| s.status = Status::Cancelled, &notify);
                return;
            }
            Err(e) => Err(e.to_string()),
        };
        if cancel.is_cancelled() {
            set(state, |s| s.status = Status::Cancelled, &notify);
            return;
        }
        if let Err(e) = result {
            echo_platform::warn!("download {}: {e}", job.asset.file);
            set(state, |s| s.status = Status::Failed(e), &notify);
            return;
        }
    }
    set(state, |s| s.status = Status::Done, &notify);
}

#[cfg(test)]
mod tests {
    use super::*;
    use echo_brain::llama::ROUTER_MODEL_Q3_MIN_BYTES;
    use echo_core::download::{part_path, Response};
    use std::collections::VecDeque;
    use std::io::Cursor;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("echo-fetch-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    struct StubTransport {
        answers: Mutex<VecDeque<Result<Vec<u8>, String>>>,
        cancel_after_first_read: Option<CancelToken>,
    }

    struct CancellingReader {
        data: Cursor<Vec<u8>>,
        cancel: CancelToken,
    }

    impl Read for CancellingReader {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            let n = self.data.read(buf)?;
            if n > 0 {
                self.cancel.cancel();
            }
            Ok(n)
        }
    }

    impl Transport for StubTransport {
        fn get(&self, _url: &str, _offset: u64) -> Result<Response, String> {
            let bytes = self.answers.lock().unwrap().pop_front().unwrap_or_else(|| Err("no answer".into()))?;
            let len = bytes.len() as u64;
            let body: Box<dyn Read> = match &self.cancel_after_first_read {
                Some(cancel) => Box::new(CancellingReader { data: Cursor::new(bytes), cancel: cancel.clone() }),
                None => Box::new(Cursor::new(bytes)),
            };
            Ok(Response { status: 200, range_start: None, content_length: Some(len), body })
        }
    }

    #[test]
    fn local_jobs_reflect_missing_gpu_and_model_files() {
        let data = temp_dir("local-jobs");
        let voice = data.join("voice");

        let cpu = local_jobs(&data, Some(&voice), false);
        assert_eq!(cpu.iter().map(|j| j.item).collect::<Vec<_>>(), vec![Item::LlamaServer, Item::LlamaModel]);
        let gpu = local_jobs(&data, Some(&voice), true);
        assert_eq!(
            gpu.iter().map(|j| j.item).collect::<Vec<_>>(),
            vec![Item::LlamaServer, Item::LlamaRuntime, Item::LlamaModel]
        );

        fs::create_dir_all(data.join("bin").join("llama")).unwrap();
        fs::write(data.join("bin").join("llama").join("llama.version"), llama_version(false)).unwrap();
        fs::write(data.join("bin").join("llama").join("llama-server.exe"), b"exe").unwrap();
        let cpu_only_model = local_jobs(&data, Some(&voice), false);
        assert_eq!(cpu_only_model.iter().map(|j| j.item).collect::<Vec<_>>(), vec![Item::LlamaModel]);
        let gpu_still_needs_bin = local_jobs(&data, Some(&voice), true);
        assert_eq!(
            gpu_still_needs_bin.iter().map(|j| j.item).collect::<Vec<_>>(),
            vec![Item::LlamaServer, Item::LlamaRuntime, Item::LlamaModel]
        );

        fs::create_dir_all(data.join("models")).unwrap();
        let q3 = fs::File::create(data.join("models").join(ROUTER_MODEL_Q3)).unwrap();
        q3.set_len(ROUTER_MODEL_Q3_MIN_BYTES + 1).unwrap();
        assert!(local_jobs(&data, Some(&voice), false).is_empty());

        let _ = fs::remove_dir_all(&data);
    }

    #[test]
    fn tts_jobs_detect_missing_piper_and_selected_voice() {
        let data = temp_dir("tts-jobs");
        let voice = data.join("voice");

        let all = tts_jobs(&data, &voice, "en_US-amy-medium", "", None);
        assert_eq!(
            all.iter().map(|j| j.item).collect::<Vec<_>>(),
            vec![Item::Piper, Item::VoiceConfig, Item::VoiceModel]
        );
        assert_eq!(all[1].asset.file, "en_US-kristin-medium.onnx.json");
        assert_eq!(all[2].asset.file, "en_US-kristin-medium.onnx");
        assert_eq!(all[0].asset.sha256, piper_archive().sha256);
        assert_eq!(all[0].asset.bytes, 22_477_236);
        assert_eq!(all[1].asset.sha256, "5681426d4aead22195de70531eeeeddb46493cfaffc5764b2ea3db73428b651c");
        assert_eq!(all[1].asset.bytes, 4968);
        assert_eq!(all[2].asset.sha256, "5849957f929cbf720c258f8458692d6103fff2f0e3d3b19c8259474bb06a18d4");
        assert_eq!(all[2].asset.bytes, 63_531_379);

        fs::create_dir_all(voice.join("piper")).unwrap();
        fs::write(voice.join("piper").join("piper.exe"), b"piper").unwrap();
        fs::create_dir_all(voice.join("models")).unwrap();
        fs::write(voice.join("models").join("en_US-kristin-medium.onnx.json"), b"{}").unwrap();
        let only_model = tts_jobs(&data, &voice, "en_US-amy-medium", "", None);
        assert_eq!(only_model.iter().map(|j| j.item).collect::<Vec<_>>(), vec![Item::VoiceModel]);

        fs::write(voice.join("models").join("en_US-kristin-medium.onnx"), b"onnx").unwrap();
        assert!(tts_jobs(&data, &voice, "en_US-amy-medium", "", None).is_empty());

        let _ = fs::remove_dir_all(&data);
    }

    #[test]
    fn cancelling_keeps_part_file_and_existing_install() {
        let data = temp_dir("cancel");
        let old_dir = data.join("bin").join("llama");
        fs::create_dir_all(&old_dir).unwrap();
        fs::write(old_dir.join("llama-server.exe"), b"old-build").unwrap();

        let job = Job {
            item: Item::LlamaServer,
            asset: Asset {
                url: "https://example.invalid/llama.zip".into(),
                file: "llama.zip".into(),
                bytes: 16,
                sha256: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
            },
            dir: data.join("downloads").join("llama"),
            unpack: Some(Unpack::Llama {
                archives: vec![data.join("downloads").join("llama").join("llama.zip")],
                dest: old_dir.clone(),
                gpu: false,
            }),
        };
        let cancel = CancelToken::new();
        let transport = StubTransport {
            answers: Mutex::new(VecDeque::from([Ok(vec![1, 2, 3, 4])])),
            cancel_after_first_read: Some(cancel.clone()),
        };
        let state = Mutex::new(State {
            item: Item::LlamaServer,
            index: 1,
            count: 1,
            done: 0,
            total: 16,
            status: Status::Downloading,
        });

        run_jobs(std::slice::from_ref(&job), &data.join("downloads"), &transport, &cancel, &state, &|_| false, || {});
        let final_state = state.lock().unwrap().clone();
        assert_eq!(final_state.status, Status::Cancelled);
        assert!(part_path(&job.dir.join("llama.zip")).is_file());
        assert_eq!(fs::read(old_dir.join("llama-server.exe")).unwrap(), b"old-build");

        let _ = fs::remove_dir_all(&data);
    }

    #[test]
    fn failed_checksum_removes_part_file_and_keeps_existing_install() {
        let data = temp_dir("bad-hash");
        let old_model = data.join("models").join(ROUTER_MODEL_Q4);
        fs::create_dir_all(old_model.parent().unwrap()).unwrap();
        fs::write(&old_model, b"old-model").unwrap();

        let job = Job {
            item: Item::LlamaModel,
            asset: Asset {
                url: ROUTER_MODEL_Q4_URL.into(),
                file: ROUTER_MODEL_Q4.into(),
                bytes: 4,
                sha256: ROUTER_MODEL_Q4_SHA256,
            },
            dir: data.join("models"),
            unpack: None,
        };
        let cancel = CancelToken::new();
        let transport = StubTransport {
            answers: Mutex::new(VecDeque::from([Ok(b"bad!".to_vec())])),
            cancel_after_first_read: None,
        };
        let state = Mutex::new(State {
            item: Item::LlamaModel,
            index: 1,
            count: 1,
            done: 0,
            total: 4,
            status: Status::Downloading,
        });

        run_jobs(std::slice::from_ref(&job), &data.join("downloads"), &transport, &cancel, &state, &|_| false, || {});
        let final_state = state.lock().unwrap().clone();
        assert!(matches!(final_state.status, Status::Failed(ref m) if m.contains("hash")));
        assert!(!part_path(&old_model).exists());
        assert_eq!(fs::read(&old_model).unwrap(), b"old-model");

        let _ = fs::remove_dir_all(&data);
    }

    /// A zip holding `files`, made by the same `tar` that unpacks it.
    fn zip_of(root: &Path, name: &str, files: &[&str]) -> Vec<u8> {
        let src = root.join(format!("{name}-src"));
        for file in files {
            fs::create_dir_all(src.join(file).parent().unwrap()).unwrap();
            fs::write(src.join(file), b"fake").unwrap();
        }
        let zip = root.join(name);
        let system = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        let mut tar = std::process::Command::new(system.join("System32").join("tar.exe"));
        tar.arg("-a").arg("-cf").arg(&zip).arg("-C").arg(&src).arg(".");
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut tar, 0x0800_0000); // CREATE_NO_WINDOW
        assert!(tar.status().unwrap().success());
        fs::read(zip).unwrap()
    }

    fn install(data: &Path, jobs: &mut [Job], answers: Vec<Vec<u8>>) -> Status {
        for (job, bytes) in jobs.iter_mut().zip(&answers) {
            job.asset.bytes = bytes.len() as u64;
            job.asset.sha256 = Box::leak(echo_core::update::sha256::hash_hex(bytes).into_boxed_str());
        }
        let transport =
            StubTransport { answers: Mutex::new(answers.into_iter().map(Ok).collect()), cancel_after_first_read: None };
        let state = Mutex::new(State {
            item: jobs[0].item,
            index: 1,
            count: jobs.len(),
            done: 0,
            total: 0,
            status: Status::Downloading,
        });
        run_jobs(jobs, &data.join("downloads"), &transport, &CancelToken::new(), &state, &|_| false, || {});
        let status = state.lock().unwrap().status.clone();
        status
    }

    #[test]
    fn a_resumed_part_file_that_was_damaged_is_fetched_anew() {
        let data = temp_dir("damaged");
        let job = Job {
            item: Item::Model,
            asset: Asset {
                url: "u".into(),
                file: "m.bin".into(),
                bytes: 3,
                sha256: "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
            },
            dir: data.clone(),
            unpack: None,
        };
        fs::write(part_path(&data.join("m.bin")), [0; 3]).unwrap();
        let transport =
            StubTransport { answers: Mutex::new(VecDeque::from([Ok(b"abc".to_vec())])), cancel_after_first_read: None };
        let first = State { item: Item::Model, index: 1, count: 1, done: 0, total: 3, status: Status::Downloading };
        let state = Mutex::new(first);
        run_jobs(&[job], &data, &transport, &CancelToken::new(), &state, &|_| false, || {});
        assert_eq!(state.lock().unwrap().status, Status::Done);
        assert_eq!(fs::read(data.join("m.bin")).unwrap(), b"abc");
        let _ = fs::remove_dir_all(&data);
    }

    #[test]
    fn a_cancel_during_a_transfer_is_not_taken_for_a_bad_network() {
        /// Like the real transport when its request is cut off: the cancel comes back as an error.
        struct CutOff(CancelToken);
        impl Transport for CutOff {
            fn get(&self, _url: &str, _offset: u64) -> Result<Response, String> {
                self.0.cancel();
                Err("cancelled".into())
            }
        }
        let data = temp_dir("cut-off");
        let job = Job {
            item: Item::Model,
            asset: Asset { url: "u".into(), file: "m.bin".into(), bytes: 4, sha256: "" },
            dir: data.clone(),
            unpack: None,
        };
        let cancel = CancelToken::new();
        let first = State { item: Item::Model, index: 1, count: 1, done: 0, total: 4, status: Status::Downloading };
        let state = Mutex::new(first);
        // The warning and the pause are in the same branch: no pause, no line in the log.
        let pause = |_| -> bool { panic!("waited for the network") };
        let waited = || assert_ne!(state.lock().unwrap().status, Status::Waiting);
        run_jobs(&[job], &data, &CutOff(cancel.clone()), &cancel, &state, &pause, waited);
        assert_eq!(state.lock().unwrap().status, Status::Cancelled);
        let _ = fs::remove_dir_all(&data);
    }

    #[test]
    fn a_dropped_network_is_retried_with_growing_pauses() {
        let data = temp_dir("retry");
        let job = Job {
            item: Item::Model,
            asset: Asset { url: "u".into(), file: "m.bin".into(), bytes: 4, sha256: "" },
            dir: data.clone(),
            unpack: None,
        };
        let away = || Err("no network".to_string());
        // Two failed tries, two bytes, a cut, one more failure, then all of it.
        let answers = [away(), away(), Ok(b"ab".to_vec()), away(), Ok(b"abcd".to_vec())];
        let transport = StubTransport { answers: Mutex::new(answers.into()), cancel_after_first_read: None };
        let first = State { item: Item::Model, index: 1, count: 1, done: 0, total: 4, status: Status::Downloading };
        let (state, pauses) = (Mutex::new(first), Mutex::new(Vec::new()));
        let pause = |tries| {
            assert_eq!(state.lock().unwrap().status, Status::Waiting);
            pauses.lock().unwrap().push(tries);
            true
        };
        run_jobs(&[job], &data, &transport, &CancelToken::new(), &state, &pause, || {});
        assert_eq!(state.lock().unwrap().status, Status::Done);
        assert_eq!(*pauses.lock().unwrap(), [0, 1, 0, 1], "progress starts the pauses over");
        assert_eq!(fs::read(data.join("m.bin")).unwrap(), b"abcd");
        let _ = fs::remove_dir_all(&data);
    }

    #[test]
    fn downloads_land_where_the_model_and_the_voice_are_looked_for() {
        let data = temp_dir("install");
        let voice = data.join("voice");

        let mut jobs = local_jobs(&data, Some(&voice), true);
        let server = zip_of(&data, "server.zip", &["llama-server.exe", "llama-server-impl.dll"]);
        let runtime = zip_of(&data, "cuda.zip", &["cudart64_12.dll", "cublas64_12.dll"]);
        assert_eq!(install(&data, &mut jobs, vec![server, runtime, b"model".to_vec()]), Status::Done);
        assert!(find_llama_server(&data, Some(&voice), true).is_some());
        assert!(data.join("models").join(ROUTER_MODEL_Q4).is_file());
        assert!(!data.join("downloads").join("llama").join(llama_archives(true)[0].file).exists());

        let mut jobs = tts_jobs(&data, &voice, "en_US-kristin-medium", "", None);
        let piper = zip_of(&data, "piper.zip", &["piper/piper.exe", "piper/espeak-ng-data/phontab"]);
        assert_eq!(install(&data, &mut jobs, vec![piper, b"{}".to_vec(), b"onnx".to_vec()]), Status::Done);
        assert!(voice.join("piper").join("espeak-ng-data").join("phontab").is_file());
        assert!(tts_jobs(&data, &voice, "en_US-kristin-medium", "", None).is_empty());

        let _ = fs::remove_dir_all(&data);
    }

    #[test]
    fn an_archive_without_its_libraries_installs_nothing() {
        let data = temp_dir("incomplete");
        let voice = data.join("voice");
        let mut jobs = local_jobs(&data, Some(&voice), false);
        let server = zip_of(&data, "server.zip", &["llama-server.exe"]);
        let status = install(&data, &mut jobs, vec![server, b"model".to_vec()]);
        assert!(matches!(status, Status::Failed(ref m) if m.contains("llama-server-impl.dll")), "{status:?}");
        assert!(!data.join("bin").join("llama").exists());
        let _ = fs::remove_dir_all(&data);
    }

    #[test]
    fn state_texts_cover_all_statuses() {
        echo_core::i18n::set_language(echo_core::i18n::Language::En);
        let s = State {
            item: Item::LlamaModel,
            index: 2,
            count: 3,
            done: 512 * 1024 * 1024,
            total: 1024 * 1024 * 1024,
            status: Status::Downloading,
        };
        let d = describe_state(&s);
        assert_eq!(d.title, "Built-in model (Qwen 1.5B) (2/3)");
        assert_eq!(d.detail, "512 MB / 1.00 GB");
        assert_eq!(d.ratio, Some(0.5));

        let cancelled = describe_state(&State { count: 1, index: 1, status: Status::Cancelled, ..s.clone() });
        assert_eq!(cancelled.title, "Built-in model (Qwen 1.5B)");
        assert_eq!(cancelled.detail, "Download cancelled");

        let failed =
            describe_state(&State { count: 1, index: 1, status: Status::Failed("hash check failed".into()), ..s });
        assert!(failed.detail.contains("hash check failed"));
    }
}
