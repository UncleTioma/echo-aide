//! Generic credentials stored in Windows Credential Manager (`EchoAide/<provider>`).

use std::error::Error;
use std::ffi::c_void;
use std::fmt;
use std::ptr;
use std::sync::atomic::{compiler_fence, Ordering};

use echo_core::settings::secrets::SecretStore;
use windows::core::{Error as WinError, HRESULT, PCWSTR, PWSTR};
use windows::Win32::Foundation::ERROR_NOT_FOUND;
use windows::Win32::Security::Credentials::{
    CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST, CRED_PERSIST_LOCAL_MACHINE,
    CRED_PERSIST_SESSION, CRED_TYPE_GENERIC,
};

const TARGET_PREFIX: &str = "EchoAide/";
/// This crate's tests keep their entries in the logon session: Windows can lose a write to the
/// saved vault when several processes write at once, and test runs must not fill it anyway.
const PERSIST: CRED_PERSIST = if cfg!(test) { CRED_PERSIST_SESSION } else { CRED_PERSIST_LOCAL_MACHINE };
/// Windows `CRED_MAX_CREDENTIAL_BLOB_SIZE` (5 * 512 bytes).
const MAX_BLOB_BYTES: usize = 2560;
const CHUNK_PREFIX: &str = "__chunks:";
const CHUNK_MAX_BYTES: usize = 2000;
/// A damaged header must not turn into millions of reads.
const MAX_CHUNKS: usize = 64;

/// Overwrites every byte with zero using volatile stores so the optimizer cannot elide it.
fn zero_bytes(buf: &mut [u8]) {
    for b in buf.iter_mut() {
        // SAFETY: `b` points to an initialized mutable byte inside `buf`.
        unsafe { ptr::write_volatile(b, 0) };
    }
    compiler_fence(Ordering::SeqCst);
}

/// String wrapper that zeros its UTF-8 buffer on drop and redacts `Debug`.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct SecretString(String);

impl SecretString {
    pub fn new(value: String) -> Self {
        Self(value)
    }

    pub fn expose(&self) -> &str {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Transfers ownership of the inner `String` without leaving a copy behind.
    pub fn into_string(mut self) -> String {
        std::mem::take(&mut self.0)
    }
}

impl fmt::Debug for SecretString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(if self.0.is_empty() { "SecretString(empty)" } else { "SecretString(***)" })
    }
}

impl Drop for SecretString {
    fn drop(&mut self) {
        if !self.0.is_empty() {
            // SAFETY: filling a UTF-8 buffer with NUL bytes preserves valid UTF-8 before deallocation.
            let bytes = unsafe { self.0.as_bytes_mut() };
            zero_bytes(bytes);
        }
    }
}

#[derive(Debug)]
pub enum CredentialError {
    InvalidProvider,
    TooLarge { len: usize, max: usize },
    InvalidUtf8,
    Windows(WinError),
}

impl fmt::Display for CredentialError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidProvider => f.write_str("invalid credential provider name"),
            Self::TooLarge { len, max } => write!(f, "credential exceeds {max} bytes ({len})"),
            Self::InvalidUtf8 => f.write_str("credential value is not valid UTF-8"),
            Self::Windows(err) => write!(f, "credential manager error: {err}"),
        }
    }
}

impl Error for CredentialError {}

/// Builds the Credential Manager target name `EchoAide/<provider>`.
pub fn target_name(provider: &str) -> Result<String, CredentialError> {
    let trimmed = provider.trim();
    if trimmed.is_empty() || trimmed.contains(['\0', '/', '\\']) {
        return Err(CredentialError::InvalidProvider);
    }
    Ok(format!("{TARGET_PREFIX}{trimmed}"))
}

fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn is_not_found(err: &WinError) -> bool {
    err.code() == HRESULT::from_win32(ERROR_NOT_FOUND.0)
}

struct CredGuard(*mut CREDENTIALW);

impl Drop for CredGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: `self.0` came from `CredReadW` and is freed exactly once here.
            unsafe {
                let cred = &*self.0;
                if !cred.CredentialBlob.is_null() && cred.CredentialBlobSize > 0 {
                    let blob = std::slice::from_raw_parts_mut(cred.CredentialBlob, cred.CredentialBlobSize as usize);
                    zero_bytes(blob);
                }
                CredFree(self.0.cast::<c_void>());
            }
        }
    }
}

/// Reads the generic credential for `provider` (`EchoAide/<provider>`).
/// Returns `Ok(None)` when no credential exists for that target.
pub fn read(provider: &str) -> Result<Option<SecretString>, CredentialError> {
    let target = target_name(provider)?;
    let target_w = wide_z(&target);
    let mut raw: *mut CREDENTIALW = ptr::null_mut();
    // SAFETY: `target_w` is NUL-terminated for the call; `raw` is a valid out pointer.
    let res = unsafe { CredReadW(PCWSTR(target_w.as_ptr()), CRED_TYPE_GENERIC, None, &mut raw) };
    if let Err(err) = res {
        if is_not_found(&err) {
            return Ok(None);
        }
        return Err(CredentialError::Windows(err));
    }
    let _guard = CredGuard(raw);
    if raw.is_null() {
        return Ok(None);
    }
    // SAFETY: `raw` remains valid until `_guard` drops at the end of this function.
    let cred = unsafe { &*raw };
    if cred.CredentialBlob.is_null() || cred.CredentialBlobSize == 0 {
        return Ok(Some(SecretString::default()));
    }
    // SAFETY: `CredentialBlob` holds `CredentialBlobSize` initialized bytes from `CredReadW`.
    let slice = unsafe { std::slice::from_raw_parts(cred.CredentialBlob, cred.CredentialBlobSize as usize) };
    let bytes = slice.to_vec();
    match String::from_utf8(bytes) {
        Ok(s) => Ok(Some(SecretString::new(s))),
        Err(err) => {
            let mut bad = err.into_bytes();
            zero_bytes(&mut bad);
            Err(CredentialError::InvalidUtf8)
        }
    }
}

/// Writes or replaces the generic credential for `provider` (`EchoAide/<provider>`).
pub fn write(provider: &str, value: &str) -> Result<(), CredentialError> {
    let target = target_name(provider)?;
    let mut blob = value.as_bytes().to_vec();
    if blob.len() > MAX_BLOB_BYTES {
        let len = blob.len();
        zero_bytes(&mut blob);
        return Err(CredentialError::TooLarge { len, max: MAX_BLOB_BYTES });
    }
    let mut target_w = wide_z(&target);
    let mut user_w = wide_z(provider.trim());
    let blob_len = u32::try_from(blob.len()).map_err(|_| {
        zero_bytes(&mut blob);
        CredentialError::TooLarge { len: blob.len(), max: MAX_BLOB_BYTES }
    })?;
    let blob_ptr = if blob.is_empty() { ptr::null_mut() } else { blob.as_mut_ptr() };

    let cred = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: PWSTR(target_w.as_mut_ptr()),
        CredentialBlobSize: blob_len,
        CredentialBlob: blob_ptr,
        Persist: PERSIST,
        UserName: PWSTR(user_w.as_mut_ptr()),
        ..Default::default()
    };
    // SAFETY: `cred` and its `target_w`, `user_w`, and `blob` buffers stay alive during `CredWriteW`.
    let res = unsafe { CredWriteW(&cred, 0) };
    zero_bytes(&mut blob);
    res.map_err(CredentialError::Windows)
}

/// Deletes the generic credential for `provider` (`EchoAide/<provider>`).
/// Returns `Ok(false)` if no matching credential existed.
pub fn delete(provider: &str) -> Result<bool, CredentialError> {
    let target = target_name(provider)?;
    let target_w = wide_z(&target);
    // SAFETY: `target_w` is NUL-terminated and outlives the call.
    match unsafe { CredDeleteW(PCWSTR(target_w.as_ptr()), CRED_TYPE_GENERIC, None) } {
        Ok(()) => Ok(true),
        Err(err) if is_not_found(&err) => Ok(false),
        Err(err) => Err(CredentialError::Windows(err)),
    }
}

/// Adapter connecting Windows Credential Manager to `echo_core`'s [`SecretStore`] trait.
#[derive(Clone, Copy, Debug, Default)]
pub struct CredentialManagerStore;

impl SecretStore for CredentialManagerStore {
    fn get(&self, provider: &str) -> Result<Option<String>, String> {
        read(provider).map(|opt| opt.map(SecretString::into_string)).map_err(|e| e.to_string())
    }

    fn set(&mut self, provider: &str, value: &str) -> Result<(), String> {
        write(provider, value).map_err(|e| e.to_string())
    }

    fn delete(&mut self, provider: &str) -> Result<(), String> {
        delete(provider).map(|_| ()).map_err(|e| e.to_string())
    }
}

fn chunk_key(provider: &str, index: usize) -> String {
    format!("{}.{}", provider.trim(), index)
}

fn parse_chunk_count(header: &str) -> Option<usize> {
    header.strip_prefix(CHUNK_PREFIX).and_then(|s| s.parse::<usize>().ok()).filter(|n| (1..=MAX_CHUNKS).contains(n))
}

fn split_utf8_chunks(value: &str, max_bytes: usize) -> Vec<&str> {
    if value.is_empty() {
        return vec![""];
    }
    let mut out = Vec::new();
    let mut start = 0;
    while start < value.len() {
        let remaining = value.len() - start;
        if remaining <= max_bytes {
            out.push(&value[start..]);
            break;
        }
        let limit = start + max_bytes;
        let mut end = limit;
        while end > start && !value.is_char_boundary(end) {
            end -= 1;
        }
        if end == start {
            end = value[start..]
                .char_indices()
                .nth(1)
                .map_or(value.len(), |(idx, _)| start + idx);
        }
        out.push(&value[start..end]);
        start = end;
    }
    out
}

pub fn read_chunked(provider: &str) -> Result<Option<SecretString>, CredentialError> {
    let Some(head) = read(provider)? else {
        return Ok(None);
    };
    let Some(count) = parse_chunk_count(head.expose()) else {
        return Ok(Some(head));
    };
    let mut combined = String::new();
    for i in 1..=count {
        let Some(part) = read(&chunk_key(provider, i))? else {
            let mut partial = combined.into_bytes();
            zero_bytes(&mut partial);
            return Ok(None);
        };
        combined.push_str(part.expose());
    }
    Ok(Some(SecretString::new(combined)))
}

pub fn write_chunked(provider: &str, value: &str) -> Result<(), CredentialError> {
    let prev_count = read(provider)
        .ok()
        .flatten()
        .and_then(|s| parse_chunk_count(s.expose()))
        .unwrap_or(0);
    let chunks = split_utf8_chunks(value, CHUNK_MAX_BYTES);
    // Its header could not be read back, nor its parts deleted.
    if chunks.len() > MAX_CHUNKS {
        return Err(CredentialError::TooLarge { len: value.len(), max: MAX_CHUNKS * CHUNK_MAX_BYTES });
    }
    let kept = if chunks.len() <= 1 && !value.starts_with(CHUNK_PREFIX) {
        write(provider, chunks[0])?;
        0
    } else {
        let written = chunks
            .iter()
            .enumerate()
            .try_for_each(|(idx, chunk)| write(&chunk_key(provider, idx + 1), chunk))
            .and_then(|()| write(provider, &format!("{CHUNK_PREFIX}{}", chunks.len())));
        if let Err(e) = written {
            // No header names the new parts, so nothing would ever delete them.
            for i in ((prev_count + 1)..=chunks.len()).rev() {
                let _ = delete(&chunk_key(provider, i));
            }
            return Err(e);
        }
        chunks.len()
    };
    // From the last one down: an interruption leaves no gap that hides the parts after it.
    for i in ((kept + 1)..=prev_count).rev() {
        let _ = delete(&chunk_key(provider, i));
    }
    // Parts of an interrupted write, which no header counted.
    let mut i = kept.max(prev_count) + 1;
    while i <= MAX_CHUNKS && matches!(delete(&chunk_key(provider, i)), Ok(true)) {
        i += 1;
    }
    Ok(())
}

pub fn delete_chunked(provider: &str) -> Result<bool, CredentialError> {
    // Every possible part, whatever the header says: an interrupted run may have left any of them.
    // The header goes last, so a deletion that stops halfway can be repeated.
    let mut failed = None;
    for i in (1..=MAX_CHUNKS).rev() {
        if let Err(e) = delete(&chunk_key(provider, i)) {
            failed = Some(e);
        }
    }
    match failed {
        Some(e) => Err(e),
        None => delete(provider),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Foundation::{
        CloseHandle, ERROR_INVALID_PARAMETER, ERROR_NO_SUCH_LOGON_SESSION, WAIT_OBJECT_0,
    };
    use windows::Win32::Security::Credentials::{CredEnumerateW, CRED_ENUMERATE_FLAGS};
    use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};

    /// All names of these tests start so, and nothing else in the vault does.
    const TEST_PREFIX: &str = "__echo_";

    /// A provider name of this run; every entry it can have goes away with it, also after a panic.
    struct TestProvider(String);

    impl TestProvider {
        fn new(kind: &str) -> Self {
            remove_leftovers();
            Self(format!("{TEST_PREFIX}{kind}_{}", std::process::id()))
        }
    }

    impl Drop for TestProvider {
        fn drop(&mut self) {
            // By name, not through `delete_chunked`: that is what is being tested.
            let _ = delete(&self.0);
            for i in 1..=MAX_CHUNKS {
                let _ = delete(&chunk_key(&self.0, i));
            }
        }
    }

    /// The process that made a test entry: `EchoAide/__echo_chunk_test_1234.2` is 1234's.
    fn owner(target: &str) -> Option<u32> {
        let name = target.strip_prefix(TARGET_PREFIX)?.strip_prefix(TEST_PREFIX)?;
        let name = match name.rsplit_once('.') {
            Some((head, part)) if part.parse::<usize>().is_ok() => head,
            _ => name,
        };
        name.rsplit_once('_')?.1.parse().ok()
    }

    /// Only a process that is surely gone: any doubt keeps its entries.
    fn is_dead(pid: u32) -> bool {
        // SAFETY: the handle is only waited on with no timeout and closed here.
        unsafe {
            match OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
                Ok(process) => {
                    let ended = WaitForSingleObject(process, 0) == WAIT_OBJECT_0;
                    let _ = CloseHandle(process);
                    ended
                }
                Err(e) => e.code() == HRESULT::from_win32(ERROR_INVALID_PARAMETER.0),
            }
        }
    }

    /// Names (never values) of the test entries in the vault.
    fn test_targets() -> Vec<String> {
        let filter = wide_z(&format!("{TARGET_PREFIX}{TEST_PREFIX}*"));
        let (mut count, mut list) = (0u32, ptr::null_mut::<*mut CREDENTIALW>());
        // SAFETY: the filter is NUL-terminated; the returned array holds `count` entries with
        // NUL-terminated names and is freed once, after the names were copied.
        unsafe {
            if CredEnumerateW(PCWSTR(filter.as_ptr()), Some(CRED_ENUMERATE_FLAGS(0)), &mut count, &mut list).is_err() {
                return Vec::new();
            }
            let names = std::slice::from_raw_parts(list, count as usize)
                .iter()
                .filter_map(|cred| (**cred).TargetName.to_string().ok())
                .filter(|name| name.starts_with(&format!("{TARGET_PREFIX}{TEST_PREFIX}")))
                .collect();
            CredFree(list.cast::<c_void>());
            names
        }
    }

    /// A killed run cannot clean up after itself, so the next one does.
    fn remove_leftovers() {
        for target in test_targets() {
            if owner(&target).is_some_and(is_dead) {
                if let Some(provider) = target.strip_prefix(TARGET_PREFIX) {
                    let _ = delete(provider);
                }
            }
        }
    }

    /// False where the logon session has no vault at all.
    fn vault_works(provider: &str) -> bool {
        match write(provider, "probe") {
            Ok(()) => {
                delete(provider).unwrap();
                true
            }
            Err(CredentialError::Windows(e)) if e.code() == HRESULT::from_win32(ERROR_NO_SUCH_LOGON_SESSION.0) => false,
            Err(e) => panic!("write failed: {e}"),
        }
    }

    fn parts(provider: &str) -> Vec<usize> {
        (1..=MAX_CHUNKS).filter(|i| read(&chunk_key(provider, *i)).unwrap().is_some()).collect()
    }

    #[test]
    fn leftovers_are_told_by_their_process() {
        assert_eq!(owner("EchoAide/__echo_test_1234"), Some(1234));
        assert_eq!(owner("EchoAide/__echo_chunk_test_1234.3"), Some(1234));
        for other in ["EchoAide/gemini", "EchoAide/chatgpt_1234", "__echo_test_1234", "EchoAide/__echo_test"] {
            assert_eq!(owner(other), None, "{other}");
        }
        assert!(!is_dead(std::process::id()));
        let mut child = std::process::Command::new("cmd").args(["/c", "exit"]).spawn().unwrap();
        child.wait().unwrap();
        let pid = child.id();
        drop(child);
        assert!(is_dead(pid));

        // Entries of the dead process go, those of this one stay.
        let mine = TestProvider::new("sweep_test");
        if !vault_works(&mine.0) {
            return;
        }
        let dead = TestProvider(format!("{TEST_PREFIX}sweep_test_{pid}"));
        write(&mine.0, "mine").unwrap();
        write(&chunk_key(&dead.0, 2), "part without a header").unwrap();
        remove_leftovers();
        assert!(read(&mine.0).unwrap().is_some());
        assert!(parts(&dead.0).is_empty());
    }

    /// What an interrupted run leaves: parts with no header, some already missing.
    #[test]
    fn parts_without_a_header_are_cleaned_up() {
        let provider = TestProvider::new("orphan_test");
        let p = provider.0.as_str();
        if !vault_works(p) {
            return;
        }
        for i in [2, 3] {
            write(&chunk_key(p, i), "part").unwrap();
        }
        assert!(!delete_chunked(p).unwrap());
        assert!(parts(p).is_empty());

        for i in [1, 2, 3] {
            write(&chunk_key(p, i), "part").unwrap();
        }
        write_chunked(p, "short").unwrap();
        assert!(parts(p).is_empty());
        assert_eq!(read_chunked(p).unwrap().unwrap().expose(), "short");
    }

    #[test]
    fn a_failed_write_leaves_no_parts() {
        let provider = TestProvider::new("fail_test");
        if !vault_works(&provider.0) {
            return;
        }
        // Windows takes user names up to 513 units: `.9` still fits, `.10` does not.
        let long = TestProvider(format!("{}{}", &provider.0[..TEST_PREFIX.len()], {
            let tail = format!("fail_test_{}", std::process::id());
            format!("{}{tail}", "x".repeat(510 - TEST_PREFIX.len() - tail.len()))
        }));
        write(&chunk_key(&long.0, 9), "fits").unwrap();
        assert!(write(&chunk_key(&long.0, 10), "does not").is_err());
        delete(&chunk_key(&long.0, 9)).unwrap();
        assert!(write_chunked(&long.0, &"x".repeat(CHUNK_MAX_BYTES * 10)).is_err());
        for i in 1..=9 {
            assert_eq!(read(&chunk_key(&long.0, i)).unwrap(), None, "part {i}");
        }
        let huge = "x".repeat(CHUNK_MAX_BYTES * MAX_CHUNKS + 1);
        assert!(matches!(write_chunked(&provider.0, &huge), Err(CredentialError::TooLarge { .. })));
        assert!(parts(&provider.0).is_empty());
    }

    #[test]
    fn target_name_validation() {
        assert_eq!(target_name("gemini").unwrap(), "EchoAide/gemini");
        assert_eq!(target_name(" openai ").unwrap(), "EchoAide/openai");
        assert_eq!(target_name("custom.api_key").unwrap(), "EchoAide/custom.api_key");
        for bad in ["", "   ", "a/b", "a\\b", "a\0b"] {
            assert!(matches!(target_name(bad), Err(CredentialError::InvalidProvider)), "{bad:?}");
        }
    }

    #[test]
    fn secret_string_redacts_and_zeros() {
        let s = SecretString::new("super-secret-value".to_string());
        assert_eq!(format!("{s:?}"), "SecretString(***)");
        assert_eq!(s.expose(), "super-secret-value");

        let mut buf = b"secret-bytes".to_vec();
        zero_bytes(&mut buf);
        assert!(buf.iter().all(|&b| b == 0));
    }

    #[test]
    fn credential_manager_roundtrip() {
        let cleanup = TestProvider::new("test");
        let provider = cleanup.0.clone();

        match write(&provider, "test-secret-123") {
            Ok(()) => {}
            Err(CredentialError::Windows(e)) if e.code() == HRESULT::from_win32(ERROR_NO_SUCH_LOGON_SESSION.0) => {
                return;
            }
            Err(e) => panic!("write failed: {e}"),
        }

        let got = read(&provider).unwrap().unwrap();
        assert_eq!(got.expose(), "test-secret-123");

        write(&provider, "updated-secret-456").unwrap();
        let got = read(&provider).unwrap().unwrap();
        assert_eq!(got.expose(), "updated-secret-456");

        assert!(delete(&provider).unwrap());
        assert!(!delete(&provider).unwrap());
        assert_eq!(read(&provider).unwrap(), None);
    }

    #[test]
    fn utf8_chunk_splitting_respects_boundaries() {
        let ascii = "a".repeat(4500);
        let parts = split_utf8_chunks(&ascii, CHUNK_MAX_BYTES);
        assert_eq!(parts.len(), 3);
        assert!(parts.iter().all(|p| p.len() <= CHUNK_MAX_BYTES));
        assert_eq!(parts.concat(), ascii);

        let multibyte = "і".repeat(1200);
        let mb_parts = split_utf8_chunks(&multibyte, CHUNK_MAX_BYTES);
        assert_eq!(mb_parts.len(), 2);
        assert!(mb_parts.iter().all(|p| p.len() <= CHUNK_MAX_BYTES));
        assert_eq!(mb_parts.concat(), multibyte);
    }

    #[test]
    fn credential_manager_chunked_roundtrip() {
        let cleanup = TestProvider::new("chunk_test");
        let provider = cleanup.0.clone();
        let long = "x".repeat(5200);

        match write_chunked(&provider, &long) {
            Ok(()) => {}
            Err(CredentialError::Windows(e)) if e.code() == HRESULT::from_win32(ERROR_NO_SUCH_LOGON_SESSION.0) => {
                return;
            }
            Err(e) => panic!("write_chunked failed: {e}"),
        }

        assert_eq!(read_chunked(&provider).unwrap().unwrap().expose(), long);
        assert!(read(&provider).unwrap().unwrap().expose().starts_with(CHUNK_PREFIX));
        assert!(read(&chunk_key(&provider, 1)).unwrap().is_some());

        write_chunked(&provider, "short").unwrap();
        assert_eq!(read_chunked(&provider).unwrap().unwrap().expose(), "short");
        assert_eq!(read(&chunk_key(&provider, 1)).unwrap(), None);

        write_chunked(&provider, &long).unwrap();
        assert!(delete_chunked(&provider).unwrap());
        assert_eq!(read_chunked(&provider).unwrap(), None);
        assert_eq!(read(&chunk_key(&provider, 1)).unwrap(), None);
    }
}
