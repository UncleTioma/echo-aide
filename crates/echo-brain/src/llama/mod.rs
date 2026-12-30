//! Built-in `llama-server` lifecycle: lazy start on demand, health checks via `crate::http`,
//! 5-minute idle shutdown, crash backoff restarts, and Windows Job Object isolation.

mod process;
mod server;
#[cfg(windows)]
mod win;

use std::fmt;
use std::io;
use std::path::PathBuf;
use std::sync::Arc;

use crate::providers::ProviderError;

pub use process::{
    build_args, find_llama_server, find_router_model, is_valid_router_model, llama_archives, llama_version,
    new_local_key, pick_free_port, prepare_llama_port, prepare_llama_port_with_timeouts, LlamaArchive,
    DEFAULT_CACHE_RAM_MIB, DEFAULT_PORT, DEFAULT_THREADS, LLAMA_RELEASE_TAG, LOCAL_CONTEXT_SIZE, LOCAL_MODEL_ID,
    ROUTER_MODEL_Q3, ROUTER_MODEL_Q3_MIN_BYTES, ROUTER_MODEL_Q4, ROUTER_MODEL_Q4_BYTES, ROUTER_MODEL_Q4_SHA256,
    ROUTER_MODEL_Q4_URL,
};
pub use server::{
    LlamaConfig, LlamaLease, LlamaServer, DEFAULT_IDLE_TIMEOUT, MAX_RESTARTS,
};
#[cfg(windows)]
pub use win::{default_log_sink, WinPortProcesses, WinProcessSpawner};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogStream {
    Stdout,
    Stderr,
}

pub type LogSink = Arc<dyn Fn(LogStream, &str) + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProcessOwner {
    pub pid: u32,
    pub path: PathBuf,
    pub parent_alive: bool,
    pub created: u64,
}

pub trait PortProcesses: Send + Sync {
    fn listener(&self, port: u16) -> Result<Option<ProcessOwner>, LlamaError>;
    fn terminate(&self, owner: &ProcessOwner) -> Result<(), LlamaError>;
}

#[derive(Clone)]
pub struct SpawnSpec {
    pub binary: PathBuf,
    pub args: Vec<String>,
    pub port: u16,
    pub api_key: String,
}

impl fmt::Debug for SpawnSpec {
    // Redacts launch credential so it never leaks to logs or panic messages.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SpawnSpec")
            .field("binary", &self.binary)
            .field("port", &self.port)
            .field("args_len", &self.args.len())
            .finish_non_exhaustive()
    }
}

pub trait ChildProcess: Send {
    fn pid(&self) -> u32;
    fn try_wait(&mut self) -> io::Result<Option<i32>>;
    fn kill(&mut self) -> io::Result<()>;
}

pub trait ProcessSpawner: Send + Sync {
    fn spawn(&self, spec: &SpawnSpec, log_sink: LogSink) -> Result<Box<dyn ChildProcess>, LlamaError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LlamaError {
    NotConfigured(String),
    PortInUse { port: u16, message: String },
    SpawnFailed(String),
    Crashed { exit_code: Option<i32>, attempts: u32 },
    HealthTimeout { attempts: u32 },
    Cancelled,
    Io(String),
}

impl fmt::Display for LlamaError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LlamaError::NotConfigured(msg)
            | LlamaError::PortInUse { message: msg, .. }
            | LlamaError::SpawnFailed(msg)
            | LlamaError::Io(msg) => f.write_str(msg),
            LlamaError::Crashed { attempts, .. } => {
                let text = echo_core::i18n::tr_args(
                    "llama-server crashed after {attempts} restart tries",
                    &[("attempts", &attempts.to_string())],
                );
                f.write_str(&text)
            }
            LlamaError::HealthTimeout { .. } => f.write_str(echo_core::i18n::tr("llama-server health check timed out")),
            LlamaError::Cancelled => f.write_str(echo_core::i18n::tr("Cancelled")),
        }
    }
}

impl std::error::Error for LlamaError {}

impl From<LlamaError> for ProviderError {
    fn from(err: LlamaError) -> Self {
        match err {
            LlamaError::Cancelled => ProviderError::Cancelled,
            LlamaError::NotConfigured(_) | LlamaError::PortInUse { .. } | LlamaError::SpawnFailed(_) => {
                ProviderError::Unavailable(err.to_string())
            }
            LlamaError::HealthTimeout { .. } => ProviderError::Timeout,
            LlamaError::Crashed { .. } | LlamaError::Io(_) => ProviderError::Network(err.to_string()),
        }
    }
}
