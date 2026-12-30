//! The proxy Windows has set for the user.

use echo_core::proxy::WinProxy;
use windows::core::PWSTR;
use windows::Win32::Foundation::{GlobalFree, HGLOBAL};
use windows::Win32::Networking::WinHttp::{
    WinHttpGetIEProxyConfigForCurrentUser, WINHTTP_CURRENT_USER_IE_PROXY_CONFIG,
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UserProxy {
    pub fixed: Option<WinProxy>,
    /// A setup script is named. "Detect automatically" does not count: it is on by default.
    pub script: bool,
}

/// Reads the registry only, no network: fit to be asked before each request, so that a change in
/// Windows settings counts at once.
pub fn user() -> UserProxy {
    let mut config = WINHTTP_CURRENT_USER_IE_PROXY_CONFIG::default();
    // SAFETY: the struct is ours and outlives the call.
    if unsafe { WinHttpGetIEProxyConfigForCurrentUser(&mut config) }.is_err() {
        return UserProxy::default();
    }
    let [script, server, bypass] = [config.lpszAutoConfigUrl, config.lpszProxy, config.lpszProxyBypass].map(take);
    UserProxy {
        fixed: (!server.trim().is_empty()).then_some(WinProxy { server, bypass }),
        script: !script.trim().is_empty(),
    }
}

/// Copies a string of the answer and frees it.
fn take(text: PWSTR) -> String {
    if text.is_null() {
        return String::new();
    }
    // SAFETY: a zero-terminated string the call allocated for us with GlobalAlloc; it is read once
    // and freed once.
    unsafe {
        let copy = String::from_utf16_lossy(text.as_wide());
        let _ = GlobalFree(Some(HGLOBAL(text.0.cast())));
        copy
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn it_can_be_asked_before_every_request() {
        let first = super::user();
        let started = std::time::Instant::now();
        for _ in 0..100 {
            assert_eq!(super::user(), first);
        }
        assert!(started.elapsed().as_millis() < 1000, "{:?}", started.elapsed());
    }
}
