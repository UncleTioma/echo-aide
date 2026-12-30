use std::collections::hash_map::RandomState;
use std::fs;
use std::hash::BuildHasher;
use std::io;
use std::net::TcpListener;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use echo_core::i18n::tr_args;

use super::{LlamaError, PortProcesses};
use crate::http::CancelToken;

pub const DEFAULT_PORT: u16 = 11435;
pub const LOCAL_MODEL_ID: &str = "qwen2.5:1.5b";
pub const LLAMA_RELEASE_TAG: &str = "b11910";
pub const ROUTER_MODEL_Q4: &str = "qwen2.5-1.5b-instruct-q4_k_m.gguf";
pub const ROUTER_MODEL_Q3: &str = "qwen2.5-1.5b-instruct-q3_k_m.gguf";
pub const ROUTER_MODEL_Q4_BYTES: u64 = 1_117_320_736;
pub const ROUTER_MODEL_Q4_SHA256: &str = "6a1a2eb6d15622bf3c96857206351ba97e1af16c30d7a74ee38970e434e9407e";
pub const ROUTER_MODEL_Q4_URL: &str =
    "https://huggingface.co/Qwen/Qwen2.5-1.5B-Instruct-GGUF/resolve/main/qwen2.5-1.5b-instruct-q4_k_m.gguf";
pub const ROUTER_MODEL_Q3_MIN_BYTES: u64 = 50 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LlamaArchive {
    pub file: &'static str,
    pub url: &'static str,
    pub sha256: &'static str,
}

const LLAMA_CUDA_ARCHIVES: [LlamaArchive; 2] = [
    LlamaArchive {
        file: "llama-b11910-bin-win-cuda-12.4-x64.zip",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b11910/llama-b11910-bin-win-cuda-12.4-x64.zip",
        sha256: "80154c6712344567c40731f2e56ce90236f59b9b19c97457af550dc5fcc6917d",
    },
    LlamaArchive {
        file: "cudart-llama-bin-win-cuda-12.4-x64.zip",
        url: "https://github.com/ggml-org/llama.cpp/releases/download/b11910/cudart-llama-bin-win-cuda-12.4-x64.zip",
        sha256: "8c79a9b226de4b3cacfd1f83d24f962d0773be79f1e7b75c6af4ded7e32ae1d6",
    },
];

const LLAMA_CPU_ARCHIVES: [LlamaArchive; 1] = [LlamaArchive {
    file: "llama-b11910-bin-win-cpu-x64.zip",
    url: "https://github.com/ggml-org/llama.cpp/releases/download/b11910/llama-b11910-bin-win-cpu-x64.zip",
    sha256: "2a6b2fd86e5bb115b733a8c04d768a7dc14816568674c464fbddb11990972f9b",
}];

pub fn llama_archives(has_nvidia_gpu: bool) -> &'static [LlamaArchive] {
    if has_nvidia_gpu {
        &LLAMA_CUDA_ARCHIVES
    } else {
        &LLAMA_CPU_ARCHIVES
    }
}
pub const LOCAL_CONTEXT_SIZE: u32 = 2048;
pub const DEFAULT_THREADS: u32 = 4;
pub const DEFAULT_CACHE_RAM_MIB: u32 = 128;

const PORT_RELEASE_TIMEOUT: Duration = Duration::from_secs(3);
const PORT_RELEASE_POLL: Duration = Duration::from_millis(50);

pub fn llama_version(has_nvidia_gpu: bool) -> &'static str {
    if has_nvidia_gpu {
        "b11910 cuda12.4"
    } else {
        "b11910 cpu"
    }
}

pub fn is_valid_router_model(file_name: &str, byte_len: u64) -> bool {
    if file_name == ROUTER_MODEL_Q4 {
        byte_len == ROUTER_MODEL_Q4_BYTES
    } else if file_name == ROUTER_MODEL_Q3 {
        byte_len > ROUTER_MODEL_Q3_MIN_BYTES
    } else {
        false
    }
}

pub fn find_llama_server(data_dir: &Path, voice_dir: Option<&Path>, has_nvidia_gpu: bool) -> Option<PathBuf> {
    let expected_ver = llama_version(has_nvidia_gpu);
    let mut dirs = vec![data_dir.join("bin").join("llama")];
    if let Some(vd) = voice_dir.filter(|p| !p.as_os_str().is_empty()) {
        dirs.push(vd.join("llama"));
        dirs.push(vd.join("bin").join("llama"));
    } else {
        let voice = data_dir.join("voice");
        dirs.push(voice.join("llama"));
        dirs.push(voice.join("bin").join("llama"));
    }
    for dir in dirs {
        let Ok(marker) = fs::read_to_string(dir.join("llama.version")) else {
            continue;
        };
        if marker.trim() != expected_ver {
            continue;
        }
        let exe = dir.join("llama-server.exe");
        if fs::metadata(&exe).is_ok_and(|m| m.is_file() && m.len() > 0) {
            return Some(exe);
        }
    }
    None
}

pub fn find_router_model(data_dir: &Path, voice_dir: Option<&Path>) -> Option<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(vd) = voice_dir.filter(|p| !p.as_os_str().is_empty()) {
        dirs.push(vd.join("models"));
    } else {
        dirs.push(data_dir.join("voice").join("models"));
    }
    dirs.push(data_dir.join("models"));

    for model in [ROUTER_MODEL_Q4, ROUTER_MODEL_Q3] {
        for dir in &dirs {
            let path = dir.join(model);
            if let Ok(meta) = fs::metadata(&path) {
                if meta.is_file() && is_valid_router_model(model, meta.len()) {
                    return Some(path);
                }
            }
        }
    }
    None
}

pub fn build_args(model_path: &Path, port: u16, api_key: Option<&str>, cache_ram_mib: u32) -> Vec<String> {
    let mut args = vec![
        "-m".to_string(),
        model_path.to_string_lossy().into_owned(),
        "--host".to_string(),
        "127.0.0.1".to_string(),
        "--port".to_string(),
        port.to_string(),
        "-c".to_string(),
        LOCAL_CONTEXT_SIZE.to_string(),
        "--threads".to_string(),
        DEFAULT_THREADS.to_string(),
        "-np".to_string(),
        "1".to_string(),
        "--cache-ram".to_string(),
        cache_ram_mib.to_string(),
    ];
    if let Some(key) = api_key.filter(|k| !k.is_empty()) {
        args.push("--api-key".to_string());
        args.push(key.to_string());
    }
    args
}

pub fn pick_free_port() -> Result<u16, LlamaError> {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .map_err(|e| LlamaError::Io(format!("failed to bind ephemeral port: {e}")))?;
    let port = listener
        .local_addr()
        .map_err(|e| LlamaError::Io(format!("failed to inspect ephemeral port: {e}")))?
        .port();
    Ok(port)
}

/// Generates a fresh 128-bit in-memory launch credential seeded from OS randomness (`RandomState`).
pub fn new_local_key() -> String {
    static SEQ: AtomicU64 = AtomicU64::new(1);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let a = RandomState::new().hash_one(seq);
    let b = RandomState::new().hash_one(seq ^ 0x9e37_79b9_7f4a_7c15);
    format!("{a:016x}{b:016x}")
}

pub fn prepare_llama_port(
    port: u16,
    binary: &Path,
    processes: &dyn PortProcesses,
    cancel: &CancelToken,
) -> Result<(), LlamaError> {
    prepare_llama_port_with_timeouts(port, binary, processes, cancel, PORT_RELEASE_TIMEOUT, PORT_RELEASE_POLL)
}

pub fn prepare_llama_port_with_timeouts(
    port: u16,
    binary: &Path,
    processes: &dyn PortProcesses,
    cancel: &CancelToken,
    release_timeout: Duration,
    poll_interval: Duration,
) -> Result<(), LlamaError> {
    let Some(owner) = processes.listener(port).map_err(|e| {
        LlamaError::Io(tr_args(
            "Failed to inspect port {port}: {err}",
            &[("port", &port.to_string()), ("err", &e.to_string())],
        ))
    })?
    else {
        return Ok(());
    };

    let expected = abs_path(binary).map_err(|e| LlamaError::Io(e.to_string()))?;
    let actual = abs_path(&owner.path).map_err(|e| LlamaError::Io(e.to_string()))?;
    if !same_path(&expected, &actual) || !is_llama_server_exe(&actual) || owner.parent_alive {
        let name = actual.file_name().and_then(|n| n.to_str()).unwrap_or("unknown");
        return Err(LlamaError::PortInUse {
            port,
            message: tr_args(
                "Port {port} is in use by another program ({program})",
                &[("port", &port.to_string()), ("program", name)],
            ),
        });
    }

    processes.terminate(&owner).map_err(|e| {
        LlamaError::Io(tr_args(
            "Failed to terminate orphaned llama-server: {err}",
            &[("err", &e.to_string())],
        ))
    })?;

    let deadline = Instant::now() + release_timeout;
    loop {
        let current = processes.listener(port).map_err(|e| {
            LlamaError::Io(tr_args(
                "Failed to inspect port {port}: {err}",
                &[("port", &port.to_string()), ("err", &e.to_string())],
            ))
        })?;
        if current.is_none() {
            return Ok(());
        }
        if cancel.is_cancelled() {
            return Err(LlamaError::Cancelled);
        }
        if Instant::now() >= deadline {
            return Err(LlamaError::PortInUse {
                port,
                message: tr_args(
                    "Port {port} did not become free after stopping llama-server",
                    &[("port", &port.to_string())],
                ),
            });
        }
        std::thread::sleep(poll_interval);
    }
}

fn abs_path(p: &Path) -> io::Result<PathBuf> {
    let joined = if p.is_absolute() { p.to_path_buf() } else { std::env::current_dir()?.join(p) };
    let mut out = PathBuf::new();
    for comp in joined.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    Ok(out)
}

fn normalize_path_key(p: &Path) -> String {
    let s = p.to_string_lossy();
    let s = s.strip_prefix(r"\\?\").unwrap_or(&s);
    s.replace('/', "\\").to_lowercase()
}

fn same_path(a: &Path, b: &Path) -> bool {
    normalize_path_key(a) == normalize_path_key(b)
}

fn is_llama_server_exe(p: &Path) -> bool {
    p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.eq_ignore_ascii_case("llama-server.exe"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llama::ProcessOwner;
    use std::sync::Mutex;

    struct FakePortProcesses {
        owner: Mutex<Option<ProcessOwner>>,
        killed: Mutex<bool>,
        keep_after_kill: bool,
    }

    impl FakePortProcesses {
        fn new(owner: Option<ProcessOwner>) -> Self {
            Self { owner: Mutex::new(owner), killed: Mutex::new(false), keep_after_kill: false }
        }
    }

    impl PortProcesses for FakePortProcesses {
        fn listener(&self, _port: u16) -> Result<Option<ProcessOwner>, LlamaError> {
            Ok(self.owner.lock().unwrap().clone())
        }

        fn terminate(&self, _owner: &ProcessOwner) -> Result<(), LlamaError> {
            *self.killed.lock().unwrap() = true;
            if !self.keep_after_kill {
                *self.owner.lock().unwrap() = None;
            }
            Ok(())
        }
    }

    #[test]
    fn prepare_llama_port_cases() {
        let base = std::env::temp_dir().join(format!("echo-llama-port-{}", std::process::id()));
        let binary = base.join("bin").join("llama-server.exe");
        let other_dir_llama = base.join("other").join("llama-server.exe");
        let foreign = base.join("bin").join("other.exe");

        struct Case<'a> {
            name: &'a str,
            owner: Option<ProcessOwner>,
            want_kill: bool,
            want_err: bool,
            contains: &'a str,
        }

        let cases = [
            Case { name: "free", owner: None, want_kill: false, want_err: false, contains: "" },
            Case {
                name: "orphan",
                owner: Some(ProcessOwner { pid: 10, path: binary.clone(), parent_alive: false, created: 1 }),
                want_kill: true,
                want_err: false,
                contains: "",
            },
            Case {
                name: "live parent",
                owner: Some(ProcessOwner { pid: 11, path: binary.clone(), parent_alive: true, created: 1 }),
                want_kill: false,
                want_err: true,
                contains: "llama-server.exe",
            },
            Case {
                name: "foreign",
                owner: Some(ProcessOwner { pid: 12, path: foreign, parent_alive: false, created: 1 }),
                want_kill: false,
                want_err: true,
                contains: "other.exe",
            },
            Case {
                name: "other install",
                owner: Some(ProcessOwner { pid: 13, path: other_dir_llama, parent_alive: false, created: 1 }),
                want_kill: false,
                want_err: true,
                contains: "llama-server.exe",
            },
        ];

        let cancel = CancelToken::new();
        for tc in cases {
            let procs = FakePortProcesses::new(tc.owner);
            let res = prepare_llama_port(DEFAULT_PORT, &binary, &procs, &cancel);
            assert_eq!(res.is_err(), tc.want_err, "case {}: {:?}", tc.name, res);
            assert_eq!(*procs.killed.lock().unwrap(), tc.want_kill, "case {}", tc.name);
            if let Err(e) = res {
                let msg = e.to_string();
                assert!(msg.contains(tc.contains), "case {}: {msg}", tc.name);
            }
        }
    }

    #[test]
    fn prepare_llama_port_times_out_if_port_stays_busy() {
        let base = std::env::temp_dir().join(format!("echo-llama-timeout-{}", std::process::id()));
        let binary = base.join("llama-server.exe");
        let procs = FakePortProcesses {
            owner: Mutex::new(Some(ProcessOwner { pid: 42, path: binary.clone(), parent_alive: false, created: 9 })),
            killed: Mutex::new(false),
            keep_after_kill: true,
        };
        let err = prepare_llama_port_with_timeouts(
            DEFAULT_PORT,
            &binary,
            &procs,
            &CancelToken::new(),
            Duration::from_millis(30),
            Duration::from_millis(5),
        )
        .unwrap_err();
        assert!(matches!(err, LlamaError::PortInUse { port: DEFAULT_PORT, .. }));
        assert!(*procs.killed.lock().unwrap());
    }

    #[test]
    fn build_args_includes_cache_ram_128_and_api_key() {
        let model = Path::new(r"C:\models\qwen.gguf");
        let args = build_args(model, 12345, Some("secret-key"), DEFAULT_CACHE_RAM_MIB);
        assert_eq!(
            args,
            vec![
                "-m",
                r"C:\models\qwen.gguf",
                "--host",
                "127.0.0.1",
                "--port",
                "12345",
                "-c",
                "2048",
                "--threads",
                "4",
                "-np",
                "1",
                "--cache-ram",
                "128",
                "--api-key",
                "secret-key",
            ]
        );
        let no_key = build_args(model, 12345, None, DEFAULT_CACHE_RAM_MIB);
        assert!(!no_key.contains(&"--api-key".to_string()));
    }

    #[test]
    fn find_llama_server_checks_version_and_exe() {
        let dir = std::env::temp_dir().join(format!("echo-llama-find-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let llama_dir = dir.join("bin").join("llama");
        fs::create_dir_all(&llama_dir).unwrap();
        assert_eq!(find_llama_server(&dir, None, false), None);

        fs::write(llama_dir.join("llama.version"), "b11910 cpu\n").unwrap();
        fs::write(llama_dir.join("llama-server.exe"), b"exe").unwrap();
        assert_eq!(find_llama_server(&dir, None, false), Some(llama_dir.join("llama-server.exe")));
        assert_eq!(find_llama_server(&dir, None, true), None);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn router_model_validation_rules() {
        assert!(is_valid_router_model(ROUTER_MODEL_Q4, ROUTER_MODEL_Q4_BYTES));
        assert!(!is_valid_router_model(ROUTER_MODEL_Q4, ROUTER_MODEL_Q4_BYTES - 1));
        assert!(is_valid_router_model(ROUTER_MODEL_Q3, ROUTER_MODEL_Q3_MIN_BYTES + 1));
        assert!(!is_valid_router_model(ROUTER_MODEL_Q3, ROUTER_MODEL_Q3_MIN_BYTES));
        assert!(!is_valid_router_model("other.gguf", ROUTER_MODEL_Q4_BYTES));
    }

    #[test]
    fn new_local_key_is_non_empty_and_rotates() {
        let a = new_local_key();
        let b = new_local_key();
        assert_eq!(a.len(), 32);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }

    #[test]
    fn llama_archives_match_gpu_variant() {
        let cpu = llama_archives(false);
        assert_eq!(cpu.len(), 1);
        assert!(cpu[0].file.contains("cpu"));
        assert_eq!(cpu[0].sha256.len(), 64);

        let cuda = llama_archives(true);
        assert_eq!(cuda.len(), 2);
        assert!(cuda[0].file.contains("cuda-12.4"));
        assert!(cuda[1].file.starts_with("cudart-"));
        assert_eq!(ROUTER_MODEL_Q4_SHA256.len(), 64);
    }
}
