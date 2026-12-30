//! The proxy a request goes through, from what Windows has set for the user.

/// The user's static proxy, as Windows keeps it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct WinProxy {
    /// `host:port`, or `http=host:port;https=host:port;socks=host:port`.
    pub server: String,
    /// Hosts reached directly: `*.corp.example;10.*;<local>`.
    pub bypass: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Direct,
    /// `scheme://host:port`; may hold a password, so it is not for logs.
    Proxy(String),
    /// Only a SOCKS proxy is set for this address; we cannot speak to one.
    Socks,
}

/// A program on this computer or in the home network (Ollama, LM Studio, the built-in model): the
/// proxy could not reach it, or should not see it.
pub fn is_local(host: &str) -> bool {
    let host = host.trim_matches(['[', ']']).trim_end_matches('.').to_ascii_lowercase();
    if let Ok(ip) = host.parse::<std::net::IpAddr>() {
        return match ip {
            std::net::IpAddr::V4(v4) => is_local_v4(v4),
            std::net::IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
                Some(v4) => is_local_v4(v4),
                None => v6.is_loopback() || v6.is_unspecified() || v6.is_unique_local() || v6.is_unicast_link_local(),
            },
        };
    }
    !host.contains('.') || host.ends_with(".localhost") || host.ends_with(".local")
}

fn is_local_v4(ip: std::net::Ipv4Addr) -> bool {
    ip.is_loopback() || ip.is_private() || ip.is_link_local() || ip.is_unspecified()
}

impl WinProxy {
    /// How to reach `scheme://host:port`.
    pub fn route(&self, scheme: &str, host: &str, port: u16) -> Route {
        if is_local(host) || self.is_bypassed(scheme, host, port) {
            return Route::Direct;
        }
        let mut socks = false;
        for entry in split(&self.server) {
            let Some((of, server)) = entry.split_once('=') else {
                return address(entry);
            };
            if of.eq_ignore_ascii_case(scheme) {
                return address(server);
            }
            socks |= of.eq_ignore_ascii_case("socks");
        }
        if socks {
            Route::Socks
        } else {
            Route::Direct
        }
    }

    fn is_bypassed(&self, scheme: &str, host: &str, port: u16) -> bool {
        let host = host.trim_matches(['[', ']']).to_ascii_lowercase();
        split(&self.bypass).any(|entry| {
            let entry = entry.to_ascii_lowercase();
            if entry == "<local>" {
                return !host.contains('.') && !host.contains(':');
            }
            let entry = match entry.split_once("://") {
                Some((of, rest)) if of == scheme => rest,
                Some(_) => return false,
                None => &entry,
            };
            // Not the colons of a bare IPv6 address.
            let (name, of) = match entry.rsplit_once(':') {
                Some((name, of)) if !name.contains(':') || name.ends_with(']') => (name, of.parse::<u16>().ok()),
                _ => (entry, None),
            };
            of.is_none_or(|p| p == port) && matches(name.trim_matches(['[', ']']), &host)
        })
    }
}

fn split(list: &str) -> impl Iterator<Item = &str> {
    list.split(|c: char| c == ';' || c.is_whitespace()).filter(|s| !s.is_empty())
}

fn address(server: &str) -> Route {
    match server.split_once("://") {
        Some((scheme, _)) if scheme.to_ascii_lowercase().starts_with("socks") => Route::Socks,
        Some(_) => Route::Proxy(server.into()),
        None => Route::Proxy(format!("http://{server}")),
    }
}

/// `*` stands for any run of characters.
fn matches(pattern: &str, text: &str) -> bool {
    let mut parts = pattern.split('*');
    let Some(mut rest) = text.strip_prefix(parts.next().unwrap_or_default()) else { return false };
    let mut parts = parts.peekable();
    if parts.peek().is_none() {
        return rest.is_empty();
    }
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            return rest.ends_with(part);
        }
        match rest.find(part) {
            Some(at) => rest = &rest[at + part.len()..],
            None => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proxy(server: &str, bypass: &str) -> WinProxy {
        WinProxy { server: server.into(), bypass: bypass.into() }
    }

    fn to(url: &str) -> Route {
        Route::Proxy(url.into())
    }

    #[test]
    fn one_proxy_serves_every_scheme_and_a_list_only_its_own() {
        let one = proxy("proxy.corp:8080", "");
        assert_eq!(one.route("https", "api.example.com", 443), to("http://proxy.corp:8080"));
        assert_eq!(one.route("http", "example.com", 80), to("http://proxy.corp:8080"));
        let list = proxy("http=a:1;https=b:2;socks=c:3", "");
        assert_eq!(list.route("https", "example.com", 443), to("http://b:2"));
        assert_eq!(list.route("http", "example.com", 80), to("http://a:1"));
        assert_eq!(proxy("http=a:1", "").route("https", "example.com", 443), Route::Direct);
        assert_eq!(proxy("https=https://b:2", "").route("https", "example.com", 443), to("https://b:2"));
        assert_eq!(proxy("", "").route("https", "example.com", 443), Route::Direct);
    }

    #[test]
    fn socks_is_told_apart() {
        for server in ["socks=c:3", "http=a:1;socks=c:3", "socks5://c:3"] {
            assert_eq!(proxy(server, "").route("https", "example.com", 443), Route::Socks, "{server}");
        }
    }

    #[test]
    fn programs_nearby_are_never_reached_through_a_proxy() {
        let p = proxy("proxy.corp:8080", "<-loopback>");
        for host in [
            "localhost",
            "LOCALHOST",
            "x.localhost",
            "127.0.0.1",
            "127.8.9.1",
            "[::1]",
            "0.0.0.0",
            "192.168.1.20",
            "10.0.0.4",
            "172.16.3.3",
            "nas",
            "nas.local",
            "[fe80::1]",
            "[fd00::5]",
            "[::ffff:127.0.0.1]",
        ] {
            assert_eq!(p.route("http", host, 11434), Route::Direct, "{host}");
        }
        for host in ["8.8.8.8", "172.32.0.1", "localhost.example.com", "[2001:db8::1]"] {
            assert_ne!(p.route("http", host, 80), Route::Direct, "{host}");
        }
    }

    #[test]
    fn the_bypass_list_is_read_as_windows_does() {
        let p =
            proxy("p:1", "*.corp.example;8.8.*; exact.net,x\thttps://only.tls;ported.net:8443;<local>;[2001:db8::1]");
        let direct = |scheme: &str, host: &str, port| p.route(scheme, host, port) == Route::Direct;
        assert!(direct("https", "a.Corp.example", 443) && !direct("https", "corp.example", 443));
        assert!(direct("https", "8.8.4.4", 443) && !direct("https", "8.9.4.4", 443));
        assert!(!direct("https", "exact.net", 443), "a comma does not separate");
        assert!(direct("https", "only.tls", 443) && !direct("http", "only.tls", 80));
        assert!(direct("https", "ported.net", 8443) && !direct("https", "ported.net", 443));
        assert!(direct("https", "[2001:db8::1]", 443) && !direct("https", "[2001:db8::2]", 443));
    }

    #[test]
    fn stars_match_any_run() {
        for (pattern, text, yes) in [
            ("*", "anything", true),
            ("a*c", "abc", true),
            ("a*b*c", "a1b2c", true),
            ("a*b*c", "a1c", false),
            ("ab*ba", "aba", false),
            ("abc", "abcd", false),
        ] {
            assert_eq!(matches(pattern, text), yes, "{pattern} {text}");
        }
    }
}
