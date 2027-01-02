/// Adds HTTPS only to a bare domain; shell paths and explicit schemes stay intact.
pub fn normalize_browser_target(target: &str) -> String {
    if looks_like_domain(target) {
        format!("https://{target}")
    } else {
        target.to_string()
    }
}

fn looks_like_domain(target: &str) -> bool {
    // Backslashes and whitespace belong to shell targets, never bare web addresses.
    if target.contains('\\') || target.chars().any(char::is_whitespace) {
        return false;
    }
    let authority = target.split(['/', '?', '#']).next().unwrap_or_default();
    let host = if let Some((host, port)) = authority.split_once(':') {
        if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) || port.parse::<u16>().is_err() {
            return false;
        }
        host
    } else {
        authority
    };
    let Some((_, tld)) = host.rsplit_once('.') else {
        return false;
    };
    if tld.len() < 2 || !(tld.chars().all(char::is_alphabetic) || tld.starts_with("xn--")) {
        return false;
    }
    host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_alphanumeric() || c == '-')
        })
}

#[cfg(test)]
mod tests {
    use super::normalize_browser_target;

    #[test]
    fn bare_domains_get_https() {
        for target in [
            "github.com",
            "www.github.com",
            "GitHub.COM:8443/echo/aide?q=rust#readme",
            "example.com/path",
            "example.com?query=value",
            "example.com#section",
            "example.com:443",
            "sub-domain.example.co.uk/path?query=value",
            "приклад.укр/шлях",
            "xn--e1afmkfd.xn--p1ai",
        ] {
            let expected = format!("https://{target}");
            assert_eq!(normalize_browser_target(target), expected, "{target}");
            assert_eq!(normalize_browser_target(&expected), expected);
        }
    }

    #[test]
    fn schemes_paths_and_non_domains_stay_unchanged() {
        for target in [
            "",
            "https://github.com",
            "HTTP://example.com",
            "ftp://example.com/file",
            "mailto:person@example.com",
            "about:blank",
            "shell:AppsFolder",
            "custom+app:example.com",
            "file:///C:/tools/x.com",
            r"C:\tools\x.com",
            "C:/tools/x.com",
            r"C:x.com",
            r"\\server\share\x.com",
            "//server/share/x.com",
            r".\x.com",
            "./x.com",
            "../x.com",
            "/tmp/x.com",
            "~/x.com",
            r"folder\x.com",
            "localhost",
            "localhost:8080",
            "127.0.0.1",
            "[::1]:8080",
            "search words",
            "not a.domain",
            "example..com",
            "-example.com",
            "example-.com",
            "example.c",
            "example.123",
            "example.com:abc",
            "example.com:99999",
            "user@example.com",
            "https://",
            " example.com",
            "example.com ",
        ] {
            assert_eq!(normalize_browser_target(target), target, "{target}");
        }
    }
}
