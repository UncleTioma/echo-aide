//! Which proxy a request goes through: the environment's, else the one set in Windows, else none.

use std::sync::{Once, OnceLock};

use echo_core::proxy::{is_local, Route};
use ureq::http::Uri;
use ureq::{Proxy, ProxyProtocol};

use crate::http::HttpError;

/// `None` is a direct connection. Asked for each request: the proxy may change while Echo runs.
pub(crate) fn find(uri: &Uri) -> Result<Option<Proxy>, HttpError> {
    let Some(host) = uri.host().filter(|h| !is_local(h)) else { return Ok(None) };
    static ENV: OnceLock<Option<Proxy>> = OnceLock::new();
    if let Some(proxy) = ENV.get_or_init(Proxy::try_from_env) {
        return Ok(from_env(proxy, uri));
    }
    let user = echo_platform::proxy::user();
    let Some(fixed) = user.fixed else {
        if user.script {
            static SCRIPT: Once = Once::new();
            SCRIPT.call_once(|| {
                echo_platform::warn!("the proxy setup script of Windows is not used: connecting directly")
            });
        }
        return Ok(None);
    };
    let scheme = uri.scheme_str().unwrap_or("http");
    let port = uri.port_u16().unwrap_or(if scheme == "https" { 443 } else { 80 });
    match fixed.route(scheme, host, port) {
        Route::Direct => Ok(None),
        Route::Socks => {
            tell_socks();
            Ok(None)
        }
        Route::Proxy(url) => open(&url),
    }
}

fn from_env(proxy: &Proxy, uri: &Uri) -> Option<Proxy> {
    if proxy.is_no_proxy(uri) {
        return None;
    }
    if !matches!(proxy.protocol(), ProxyProtocol::Http | ProxyProtocol::Https) {
        tell_socks();
        return None;
    }
    Some(proxy.clone())
}

fn open(url: &str) -> Result<Option<Proxy>, HttpError> {
    match Proxy::new(url) {
        Ok(p) if !p.host().is_empty() => Ok(Some(p)),
        _ => Err(HttpError::Network("the proxy address set in Windows is not valid".into())),
    }
}

fn tell_socks() {
    static SOCKS: Once = Once::new();
    SOCKS.call_once(|| echo_platform::warn!("a SOCKS proxy is not supported: connecting directly"));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_servers_are_reached_directly() {
        for url in
            ["http://127.0.0.1:11434/api", "http://localhost:1234/v1", "http://192.168.0.7:11434", "http://[::1]:8080/"]
        {
            assert_eq!(find(&url.parse().unwrap()), Ok(None), "{url}");
        }
    }

    #[test]
    fn a_socks_proxy_of_the_environment_is_passed_by() {
        let uri = "https://example.com/".parse().unwrap();
        assert!(from_env(&Proxy::new("socks5://p:1").unwrap(), &uri).is_none());
        assert!(from_env(&Proxy::new("http://p:1").unwrap(), &uri).is_some());
        let skip = Proxy::builder(ProxyProtocol::Http).host("p").no_proxy("example.com").build().unwrap();
        assert!(from_env(&skip, &uri).is_none());
    }

    #[test]
    fn a_wrong_address_is_an_error_without_the_address() {
        for url in ["http://", "http://user:secret@bad host:1", "ftp://p:1"] {
            let Err(HttpError::Network(text)) = open(url) else { panic!("{url}") };
            assert!(!text.contains("secret"));
        }
    }
}
