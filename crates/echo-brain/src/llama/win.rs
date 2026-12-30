use std::io::{self, Read};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use echo_platform::job::{tcp_listener_owner, terminate_owner, Job, ProcessOwner as PlatformOwner};

use super::{ChildProcess, LlamaError, LogSink, LogStream, PortProcesses, ProcessOwner, ProcessSpawner, SpawnSpec};

const MAX_LOG_LINE: usize = 16 * 1024;

pub fn default_log_sink() -> LogSink {
    Arc::new(|stream, line| match stream {
        LogStream::Stdout => echo_platform::info!("llama-server: {line}"),
        LogStream::Stderr => echo_platform::warn!("llama-server: {line}"),
    })
}

#[derive(Default)]
pub struct WinPortProcesses;

impl PortProcesses for WinPortProcesses {
    fn listener(&self, port: u16) -> Result<Option<ProcessOwner>, LlamaError> {
        let owner = tcp_listener_owner(port).map_err(|e| LlamaError::Io(e.to_string()))?;
        Ok(owner.map(|o| ProcessOwner { pid: o.pid, path: o.path, parent_alive: o.parent_alive, created: o.created }))
    }

    fn terminate(&self, owner: &ProcessOwner) -> Result<(), LlamaError> {
        let platform = PlatformOwner {
            pid: owner.pid,
            path: owner.path.clone(),
            parent_alive: owner.parent_alive,
            created: owner.created,
        };
        terminate_owner(&platform).map_err(|e| LlamaError::Io(e.to_string()))
    }
}

#[derive(Default)]
pub struct WinProcessSpawner;

impl ProcessSpawner for WinProcessSpawner {
    fn spawn(&self, spec: &SpawnSpec, log_sink: LogSink) -> Result<Box<dyn ChildProcess>, LlamaError> {
        if echo_platform::vc_runtime::missing_for(&spec.binary) {
            return Err(LlamaError::SpawnFailed(echo_platform::vc_runtime::message().into()));
        }
        let job = Job::new().map_err(|e| LlamaError::SpawnFailed(format!("failed to create job object: {e}")))?;
        let mut cmd = Command::new(&spec.binary);
        cmd.args(&spec.args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
        let mut child = job
            .spawn_no_window(&mut cmd)
            .map_err(|e| LlamaError::SpawnFailed(format!("failed to start llama-server: {e}")))?;

        let mut readers = Vec::new();
        if let Some(stdout) = child.stdout.take() {
            let sink = log_sink.clone();
            if let Ok(h) = thread::Builder::new()
                .name("echo-llama-stdout".into())
                .spawn(move || forward_lines(stdout, LogStream::Stdout, &sink))
            {
                readers.push(h);
            }
        }
        if let Some(stderr) = child.stderr.take() {
            if let Ok(h) = thread::Builder::new()
                .name("echo-llama-stderr".into())
                .spawn(move || forward_lines(stderr, LogStream::Stderr, &log_sink))
            {
                readers.push(h);
            }
        }
        Ok(Box::new(WinChild { child, job, readers }))
    }
}

struct WinChild {
    child: Child,
    job: Job,
    readers: Vec<JoinHandle<()>>,
}

impl ChildProcess for WinChild {
    fn pid(&self) -> u32 {
        self.child.id()
    }

    fn try_wait(&mut self) -> io::Result<Option<i32>> {
        self.child.try_wait().map(|opt| opt.map(|s| s.code().unwrap_or(1)))
    }

    fn kill(&mut self) -> io::Result<()> {
        self.job.terminate();
        let _ = self.child.kill();
        let _ = self.child.wait();
        for h in self.readers.drain(..) {
            let _ = h.join();
        }
        Ok(())
    }
}

impl Drop for WinChild {
    fn drop(&mut self) {
        let _ = self.kill();
    }
}

fn forward_lines(mut reader: impl Read, stream: LogStream, sink: &LogSink) {
    let mut buf = [0u8; 4096];
    let mut line = Vec::new();
    loop {
        match reader.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                for &b in &buf[..n] {
                    if b == b'\n' {
                        flush_line(&mut line, stream, sink);
                    } else if line.len() < MAX_LOG_LINE {
                        line.push(b);
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    flush_line(&mut line, stream, sink);
}

fn flush_line(line: &mut Vec<u8>, stream: LogStream, sink: &LogSink) {
    if line.is_empty() {
        return;
    }
    if line.last() == Some(&b'\r') {
        line.pop();
    }
    let text = String::from_utf8_lossy(line);
    if !text.is_empty() {
        sink(stream, &text);
    }
    line.clear();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::sync::Mutex;

    #[test]
    fn captures_stdout_and_stderr_without_window() {
        let logs = Arc::new(Mutex::new(Vec::<(LogStream, String)>::new()));
        let sink_logs = logs.clone();
        let sink: LogSink = Arc::new(move |stream, line| {
            sink_logs.lock().unwrap().push((stream, line.to_string()));
        });
        let spawner = WinProcessSpawner;
        let spec = SpawnSpec {
            binary: PathBuf::from("cmd"),
            args: vec!["/c".into(), "echo out-line & echo err-line 1>&2".into()],
            port: 0,
            api_key: String::new(),
        };
        let mut child = spawner.spawn(&spec, sink).unwrap();
        for _ in 0..50 {
            if child.try_wait().unwrap().is_some() {
                break;
            }
            thread::sleep(std::time::Duration::from_millis(20));
        }
        let _ = child.kill();
        let captured = logs.lock().unwrap();
        assert!(captured.iter().any(|(s, l)| *s == LogStream::Stdout && l.contains("out-line")), "{captured:?}");
        assert!(captured.iter().any(|(s, l)| *s == LogStream::Stderr && l.contains("err-line")), "{captured:?}");
    }
}
