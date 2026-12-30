//! Windows Job Object (`KILL_ON_JOB_CLOSE`), no-window child spawning, and TCP listener process inspection.

use std::ffi::c_void;
use std::io;
use std::os::windows::io::AsRawHandle;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Child, Command};
use std::sync::OnceLock;

use windows::core::{PCSTR, PCWSTR};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE, STILL_ACTIVE, WAIT_OBJECT_0};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, Thread32First, Thread32Next, PROCESSENTRY32W,
    TH32CS_SNAPPROCESS, TH32CS_SNAPTHREAD, THREADENTRY32,
};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation, SetInformationJobObject,
    TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Threading::{
    GetExitCodeProcess, GetProcessTimes, OpenProcess, OpenThread, QueryFullProcessImageNameW, ResumeThread, TerminateProcess,
    WaitForSingleObject, PROCESS_ACCESS_RIGHTS, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SET_QUOTA, PROCESS_TERMINATE, THREAD_SUSPEND_RESUME,
};

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const CREATE_SUSPENDED: u32 = 0x0000_0004;
const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
const HRESULT_ERROR_INVALID_PARAMETER: i32 = (0x8007_0000u32 | 87) as i32;
const PROCESS_SYNCHRONIZE_RIGHT: u32 = 0x0010_0000;
const AF_INET: u32 = 2;
const AF_INET6: u32 = 23;
const TCP_TABLE_OWNER_PID_LISTENER: u32 = 3;

/// Windows Job Object configured with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`.
/// Dropping the `Job` closes its handle and terminates all assigned processes.
pub struct Job(HANDLE);

// SAFETY: Win32 job object handles are kernel handles valid across threads.
unsafe impl Send for Job {}
// SAFETY: Win32 job object API calls synchronize internally in the kernel.
unsafe impl Sync for Job {}

impl Job {
    pub fn new() -> io::Result<Self> {
        // SAFETY: unnamed job with default security; handle is owned by `Job`.
        let job = Job(unsafe { CreateJobObjectW(None, PCWSTR::null()) }.map_err(io::Error::other)?);
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        // SAFETY: `info` matches `JobObjectExtendedLimitInformation` and its byte size is passed.
        unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&info).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        }
        .map_err(io::Error::other)?;
        Ok(job)
    }

    pub fn assign_child(&self, child: &Child) -> io::Result<()> {
        // SAFETY: `self.0` and `child`'s process handle remain alive for this call.
        unsafe { AssignProcessToJobObject(self.0, HANDLE(child.as_raw_handle())) }.map_err(io::Error::other)
    }

    pub fn assign_pid(&self, pid: u32) -> io::Result<()> {
        // SAFETY: opens process with only the rights required for job assignment; closed on drop.
        let handle = OwnedHandle(
            unsafe { OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, false, pid) }.map_err(io::Error::other)?,
        );
        // SAFETY: both handles are valid for the duration of the call.
        unsafe { AssignProcessToJobObject(self.0, handle.0) }.map_err(io::Error::other)
    }

    /// Spawns `cmd` with `CREATE_NO_WINDOW` in a suspended state, assigns it to this job
    /// before its main thread executes, and resumes it so no descendant can escape the job.
    pub fn spawn_no_window(&self, cmd: &mut Command) -> io::Result<Child> {
        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
        let mut child = cmd.spawn()?;
        if let Err(e) = self.assign_child(&child).and_then(|()| resume_process(child.id())) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        Ok(child)
    }

    /// Lets the processes still in the job outlive it: for a tool that ended on its own and left
    /// something running on purpose.
    pub fn release(&self) {
        let info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        // SAFETY: `info` matches `JobObjectExtendedLimitInformation` and its byte size is passed.
        let _ = unsafe {
            SetInformationJobObject(
                self.0,
                JobObjectExtendedLimitInformation,
                std::ptr::from_ref(&info).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        };
    }

    pub fn terminate(&self) {
        // SAFETY: `self.0` is a valid job handle; terminating an empty job is harmless.
        let _ = unsafe { TerminateJobObject(self.0, 1) };
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: closes the owned job handle once; `KILL_ON_JOB_CLOSE` kills remaining processes.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: closes a Win32 kernel handle opened by this module.
        let _ = unsafe { CloseHandle(self.0) };
    }
}

fn resume_process(pid: u32) -> io::Result<()> {
    // SAFETY: thread snapshot closed by `OwnedHandle`.
    let snap = OwnedHandle(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0) }.map_err(io::Error::other)?);
    let mut entry = THREADENTRY32 { dwSize: std::mem::size_of::<THREADENTRY32>() as u32, ..Default::default() };
    let mut resumed = false;
    // SAFETY: `entry.dwSize` is initialized and `snap.0` is a valid thread snapshot.
    let mut more = unsafe { Thread32First(snap.0, &mut entry) }.is_ok();
    while more {
        if entry.th32OwnerProcessID == pid {
            // SAFETY: opens target thread only for resume; closed immediately below.
            if let Ok(thread) = unsafe { OpenThread(THREAD_SUSPEND_RESUME, false, entry.th32ThreadID) } {
                let thread = OwnedHandle(thread);
                // SAFETY: `thread.0` is a valid thread handle with `THREAD_SUSPEND_RESUME`.
                resumed |= unsafe { ResumeThread(thread.0) } != u32::MAX;
            }
        }
        // SAFETY: `snap.0` and `entry` remain valid from `Thread32First`.
        more = unsafe { Thread32Next(snap.0, &mut entry) }.is_ok();
    }
    if resumed {
        Ok(())
    } else {
        Err(io::Error::other("could not resume child process"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcessOwner {
    pub pid: u32,
    pub path: PathBuf,
    pub parent_alive: bool,
    pub created: u64,
}

type GetExtendedTcpTableFn = unsafe extern "system" fn(*mut c_void, *mut u32, i32, u32, u32, u32) -> u32;

fn get_extended_tcp_table() -> Option<GetExtendedTcpTableFn> {
    static PROC: OnceLock<Option<GetExtendedTcpTableFn>> = OnceLock::new();
    *PROC.get_or_init(|| {
        let dll: Vec<u16> = "iphlpapi.dll\0".encode_utf16().collect();
        // SAFETY: `dll` is NUL-terminated; iphlpapi stays loaded for the process lifetime.
        let module = unsafe { LoadLibraryW(PCWSTR(dll.as_ptr())) }.ok()?;
        // SAFETY: `module` is valid and the symbol name is NUL-terminated ASCII.
        let symbol = unsafe { GetProcAddress(module, PCSTR(c"GetExtendedTcpTable".as_ptr().cast())) }?;
        // SAFETY: signature matches Win32 `GetExtendedTcpTable` on x86_64/x86 Windows.
        Some(unsafe { std::mem::transmute::<unsafe extern "system" fn() -> isize, GetExtendedTcpTableFn>(symbol) })
    })
}

fn listener_pid(port: u16) -> io::Result<Option<u32>> {
    let Some(call) = get_extended_tcp_table() else {
        return Err(io::Error::other("GetExtendedTcpTable unavailable"));
    };
    for family in [AF_INET, AF_INET6] {
        let mut size: u32 = 0;
        // SAFETY: query buffer size with null pointer and zero initial size.
        let first = unsafe { call(std::ptr::null_mut(), &mut size, 0, family, TCP_TABLE_OWNER_PID_LISTENER, 0) };
        if first != 0 && first != ERROR_INSUFFICIENT_BUFFER {
            return Err(io::Error::from_raw_os_error(first as i32));
        }
        for _ in 0..3 {
            if size < 4 {
                break;
            }
            let mut buf = vec![0u8; size as usize];
            // SAFETY: `buf` has at least `size` writable bytes.
            let res = unsafe { call(buf.as_mut_ptr().cast(), &mut size, 0, family, TCP_TABLE_OWNER_PID_LISTENER, 0) };
            if res == ERROR_INSUFFICIENT_BUFFER {
                continue;
            }
            if res != 0 {
                return Err(io::Error::from_raw_os_error(res as i32));
            }
            let (row_size, port_offset, pid_offset) = if family == AF_INET6 { (56, 20, 52) } else { (24, 8, 20) };
            let count = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]) as usize;
            for i in 0..count {
                let offset = 4 + i * row_size;
                if offset + row_size > buf.len() {
                    return Err(io::Error::other("incomplete TCP listener table"));
                }
                let row = &buf[offset..offset + row_size];
                let row_port = u16::from_be_bytes([row[port_offset], row[port_offset + 1]]);
                if row_port == port {
                    let pid = u32::from_le_bytes([
                        row[pid_offset],
                        row[pid_offset + 1],
                        row[pid_offset + 2],
                        row[pid_offset + 3],
                    ]);
                    if pid != 0 {
                        return Ok(Some(pid));
                    }
                }
            }
            break;
        }
    }
    Ok(None)
}

fn process_created(handle: HANDLE) -> io::Result<u64> {
    let (mut c, mut e, mut k, mut u) =
        (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    // SAFETY: `handle` is valid and all four FILETIME out-pointers live through the call.
    unsafe { GetProcessTimes(handle, &mut c, &mut e, &mut k, &mut u) }.map_err(io::Error::other)?;
    Ok((u64::from(c.dwHighDateTime) << 32) | u64::from(c.dwLowDateTime))
}

fn process_path(handle: HANDLE) -> io::Result<PathBuf> {
    let mut buf = vec![0u16; 1024];
    loop {
        let mut len = buf.len() as u32;
        // SAFETY: `buf` is writable up to `len` UTF-16 code units.
        let r = unsafe {
            QueryFullProcessImageNameW(
                handle,
                PROCESS_NAME_FORMAT(0),
                windows::core::PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
        };
        match r {
            Ok(()) => return Ok(PathBuf::from(String::from_utf16_lossy(&buf[..len as usize]))),
            Err(_) if buf.len() < 32 * 1024 => buf.resize(buf.len() * 2, 0),
            Err(e) => return Err(io::Error::other(e)),
        }
    }
}

/// Whether process `pid` is still running (a quota reader skips what a dead editor left behind).
pub fn process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    // SAFETY: the handle is queried once and closed here.
    unsafe {
        let Ok(handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else { return false };
        let mut code = 0;
        let running = GetExitCodeProcess(handle, &mut code).is_ok() && code == STILL_ACTIVE.0 as u32;
        let _ = CloseHandle(handle);
        running
    }
}

fn is_parent_alive(pid: u32, child_created: u64) -> io::Result<bool> {
    // SAFETY: process snapshot closed by `OwnedHandle`.
    let snap = OwnedHandle(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }.map_err(io::Error::other)?);
    let mut entry = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
    // SAFETY: `entry.dwSize` is set and `snap.0` is a valid process snapshot.
    let mut more = unsafe { Process32FirstW(snap.0, &mut entry) }.is_ok();
    while more {
        if entry.th32ProcessID == pid {
            if entry.th32ParentProcessID == 0 {
                return Ok(false);
            }
            let rights = PROCESS_ACCESS_RIGHTS(PROCESS_QUERY_LIMITED_INFORMATION.0 | PROCESS_SYNCHRONIZE_RIGHT);
            // SAFETY: opens parent process with query + synchronize access; closed by `OwnedHandle`.
            match unsafe { OpenProcess(rights, false, entry.th32ParentProcessID) } {
                Ok(parent) => {
                    let parent = OwnedHandle(parent);
                    let started = process_created(parent.0);
                    // SAFETY: zero-timeout wait checks exit state without blocking.
                    let status = unsafe { WaitForSingleObject(parent.0, 0) };
                    let is_alive = match started {
                        Ok(s) => s <= child_created && status != WAIT_OBJECT_0,
                        Err(_) => true,
                    };
                    return Ok(is_alive);
                }
                Err(e) => {
                    return Ok(e.code().0 != HRESULT_ERROR_INVALID_PARAMETER);
                }
            }
        }
        // SAFETY: `snap.0` and `entry` remain valid from `Process32FirstW`.
        more = unsafe { Process32NextW(snap.0, &mut entry) }.is_ok();
    }
    Ok(true)
}

/// Inspects the process currently listening on TCP `port`, if any.
pub fn tcp_listener_owner(port: u16) -> io::Result<Option<ProcessOwner>> {
    let Some(pid) = listener_pid(port)? else {
        return Ok(None);
    };
    // SAFETY: opens listener process with query-only access; closed on drop.
    let handle = OwnedHandle(
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.map_err(io::Error::other)?,
    );
    let path = process_path(handle.0)?;
    let created = process_created(handle.0)?;
    let parent_alive = is_parent_alive(pid, created)?;
    Ok(Some(ProcessOwner { pid, path, parent_alive, created }))
}

/// Terminates `owner` only after verifying its PID still refers to the exact same process instance.
pub fn terminate_owner(owner: &ProcessOwner) -> io::Result<()> {
    // SAFETY: opens target process to verify identity and terminate; closed on drop.
    let handle = OwnedHandle(
        unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_TERMINATE, false, owner.pid) }
            .map_err(io::Error::other)?,
    );
    let created = process_created(handle.0)?;
    let path = process_path(handle.0)?;
    if created != owner.created || path != owner.path {
        return Err(io::Error::other("process changed during verification"));
    }
    // SAFETY: `handle.0` belongs to the verified process and has `PROCESS_TERMINATE`.
    unsafe { TerminateProcess(handle.0, 1) }.map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::process::Stdio;
    use std::time::{Duration, Instant};

    #[test]
    fn job_spawns_and_terminates_child() {
        let job = Job::new().unwrap();
        let mut cmd = Command::new("cmd");
        cmd.args(["/c", "ping", "-n", "30", "127.0.0.1"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut child = job.spawn_no_window(&mut cmd).unwrap();
        assert!(child.try_wait().unwrap().is_none());
        job.terminate();
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            if child.try_wait().unwrap().is_some() {
                break;
            }
            assert!(Instant::now() < deadline, "child did not exit after job termination");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn tcp_listener_owner_finds_and_releases_port() {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let owner = tcp_listener_owner(port).unwrap().expect("listener must be found");
        assert_eq!(owner.pid, std::process::id());
        assert!(owner.path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("exe")));
        drop(listener);
        assert!(tcp_listener_owner(port).unwrap().is_none());
    }
}
