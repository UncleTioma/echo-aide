//! Parameter validation. Values are checked against a kind BEFORE they are interpolated;
//! a value that fails is rejected, never "cleaned" (the old Go code stripped characters).

use std::net::{Ipv4Addr, Ipv6Addr};

/// Longest accepted value for ordinary parameters.
pub const MAX_VALUE_LEN: usize = 256;
/// Longest accepted URL.
pub const MAX_URL_LEN: usize = 2048;
/// Longest accepted value for widget parameters (expressions, labels).
pub const MAX_WIDGET_VALUE_LEN: usize = 4096;

/// Characters that never reach an argv of an executed command: shell operators, quoting,
/// variable/env expansion (`$`, `%`, `^`), grouping and history expansion.
const EXEC_FORBIDDEN: &[char] =
    &['&', '|', ';', '$', '>', '<', '`', '"', '\'', '%', '^', '(', ')', '!', '\n', '\r', '\0'];

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ParamKind {
    /// Free text of a widget command; only length and control characters are checked.
    WidgetText,
    /// Free text that is placed on a command line.
    Text,
    Number,
    Integer,
    Host,
    Port,
    HttpUrl,
    UserName,
    Name,
}

/// Why a value was refused. Texts are stable keys, not user-facing strings.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reject {
    TooLong,
    Empty,
    ControlChar,
    ShellMeta,
    LeadingDash,
    PathTraversal,
    UncPath,
    EnvExpansion,
    BadNumber,
    BadHost,
    BadPort,
    BadUrl,
    BadName,
}

impl Reject {
    pub fn as_str(self) -> &'static str {
        match self {
            Reject::TooLong => "value is too long",
            Reject::Empty => "value is empty",
            Reject::ControlChar => "contains control characters",
            Reject::ShellMeta => "contains characters that are not allowed",
            Reject::LeadingDash => "must not start with '-'",
            Reject::PathTraversal => "contains '..'",
            Reject::UncPath => "network (UNC) paths are not allowed",
            Reject::EnvExpansion => "contains an environment variable reference",
            Reject::BadNumber => "is not a valid number",
            Reject::BadHost => "is not a valid host name or IP address",
            Reject::BadPort => "is not a valid port (1-65535)",
            Reject::BadUrl => "is not a valid http(s) URL",
            Reject::BadName => "is not a valid name",
        }
    }
}

/// Picks the kind of a declared parameter. Names win over the declared type for string
/// parameters, so `target` is always a host and `port` always a port.
pub fn kind_for(name: &str, declared_type: &str, is_exec: bool) -> ParamKind {
    let ty = declared_type.trim().to_ascii_lowercase();
    if !is_exec {
        return match ty.as_str() {
            "number" => ParamKind::Number,
            "integer" | "int" => ParamKind::Integer,
            _ => ParamKind::WidgetText,
        };
    }
    match ty.as_str() {
        "number" => return ParamKind::Number,
        "integer" | "int" => return ParamKind::Integer,
        _ => {}
    }
    match name {
        "target" | "domain" | "host" | "hostname" => ParamKind::Host,
        "port" => ParamKind::Port,
        "url" => ParamKind::HttpUrl,
        "username" | "user" => ParamKind::UserName,
        "project_name" | "name" => ParamKind::Name,
        _ => ParamKind::Text,
    }
}

/// Checks `value` against `kind`. Returns the value to interpolate (trimmed).
pub fn validate_value(kind: ParamKind, value: &str) -> Result<String, Reject> {
    // Checked before trimming: a trailing newline on a command parameter is not forgiven.
    if kind != ParamKind::WidgetText && value.chars().any(char::is_control) {
        return Err(Reject::ControlChar);
    }
    let v = value.trim();
    if v.is_empty() {
        return Err(Reject::Empty);
    }
    match kind {
        ParamKind::WidgetText => {
            if v.len() > MAX_WIDGET_VALUE_LEN {
                return Err(Reject::TooLong);
            }
            if v.chars().any(|c| c == '\0') {
                return Err(Reject::ControlChar);
            }
        }
        ParamKind::Text => check_text(v)?,
        ParamKind::Number => check_number(v)?,
        ParamKind::Integer => check_integer(v)?,
        ParamKind::Host => check_host(v)?,
        ParamKind::Port => check_port(v)?,
        ParamKind::HttpUrl => check_url(v)?,
        ParamKind::UserName => check_user(v)?,
        ParamKind::Name => check_name(v)?,
    }
    Ok(v.to_string())
}

fn check_len(v: &str, max: usize) -> Result<(), Reject> {
    if v.chars().count() > max {
        return Err(Reject::TooLong);
    }
    if v.chars().any(|c| c.is_control()) {
        return Err(Reject::ControlChar);
    }
    Ok(())
}

fn check_text(v: &str) -> Result<(), Reject> {
    check_len(v, MAX_VALUE_LEN)?;
    if v.contains('%') {
        return Err(Reject::EnvExpansion);
    }
    if v.chars().any(|c| EXEC_FORBIDDEN.contains(&c)) {
        return Err(Reject::ShellMeta);
    }
    if v.starts_with("\\\\") || v.starts_with("//") {
        return Err(Reject::UncPath);
    }
    if v.contains("..") {
        return Err(Reject::PathTraversal);
    }
    if v.starts_with('-') {
        return Err(Reject::LeadingDash);
    }
    Ok(())
}

fn check_number(v: &str) -> Result<(), Reject> {
    check_len(v, 64)?;
    if !v.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E')) {
        return Err(Reject::BadNumber);
    }
    match v.parse::<f64>() {
        Ok(n) if n.is_finite() => Ok(()),
        _ => Err(Reject::BadNumber),
    }
}

fn check_integer(v: &str) -> Result<(), Reject> {
    check_len(v, 20)?;
    let digits = v.strip_prefix(['-', '+']).unwrap_or(v);
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return Err(Reject::BadNumber);
    }
    v.parse::<i64>().map(|_| ()).map_err(|_| Reject::BadNumber)
}

fn check_port(v: &str) -> Result<(), Reject> {
    if v.len() > 5 || !v.chars().all(|c| c.is_ascii_digit()) {
        return Err(Reject::BadPort);
    }
    match v.parse::<u32>() {
        Ok(p) if (1..=65535).contains(&p) => Ok(()),
        _ => Err(Reject::BadPort),
    }
}

/// Host name (ASCII labels), IPv4 or IPv6 literal. No zone ids, no ports, no leading '-'.
pub fn check_host(v: &str) -> Result<(), Reject> {
    if v.len() > 253 {
        return Err(Reject::TooLong);
    }
    if v.starts_with('-') {
        return Err(Reject::LeadingDash);
    }
    if v.contains(':') {
        return v.parse::<Ipv6Addr>().map(|_| ()).map_err(|_| Reject::BadHost);
    }
    let looks_numeric = v.chars().all(|c| c.is_ascii_digit() || c == '.');
    if looks_numeric {
        return v.parse::<Ipv4Addr>().map(|_| ()).map_err(|_| Reject::BadHost);
    }
    let host = v.strip_suffix('.').unwrap_or(v);
    if host.is_empty() {
        return Err(Reject::BadHost);
    }
    for label in host.split('.') {
        let ok = !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !ok {
            return Err(Reject::BadHost);
        }
    }
    Ok(())
}

/// Validated Remote Desktop arguments, shared by direct and confirmed launches.
pub fn rdp_arguments(host: &str, username: Option<&str>) -> Result<String, Reject> {
    let host = validate_value(ParamKind::Host, host)?;
    let host = if host.contains(':') { format!("[{host}]") } else { host };
    let mut args = format!("/v:{host}");
    if let Some(user) = username.filter(|u| !u.is_empty()) {
        let user = validate_value(ParamKind::UserName, user)?;
        args.push_str(&format!(" /u:{user}"));
    }
    Ok(args)
}

/// Model-selected destinations are web addresses, including a bare host.
pub fn model_browser_url(value: &str) -> Result<String, Reject> {
    if value.chars().any(char::is_control) {
        return Err(Reject::ControlChar);
    }
    let value = value.trim();
    let url = if value.to_ascii_lowercase().starts_with("http://") || value.to_ascii_lowercase().starts_with("https://")
    {
        value.to_string()
    } else {
        check_host(value)?;
        format!("https://{value}")
    };
    validate_value(ParamKind::HttpUrl, &url)
}

fn check_url(v: &str) -> Result<(), Reject> {
    check_len(v, MAX_URL_LEN)?;
    let lower = v.to_ascii_lowercase();
    let rest = if lower.starts_with("https://") {
        &v[8..]
    } else if lower.starts_with("http://") {
        &v[7..]
    } else {
        return Err(Reject::BadUrl);
    };
    // Characters never needed in a URL given to curl; `&`, `?`, `=`, `#` are fine in an argv.
    const URL_FORBIDDEN: &[char] =
        &['|', ';', '$', '>', '<', '`', '"', '\'', '^', '(', ')', '!', '\\', '{', '}', ' ', '\t', '*'];
    if v.chars().any(|c| URL_FORBIDDEN.contains(&c) || c.is_whitespace()) {
        return Err(Reject::ShellMeta);
    }
    // Only `%XX` escapes; `%VAR%` is an environment reference.
    let bytes = v.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let ok = bytes.get(i + 1).is_some_and(u8::is_ascii_hexdigit)
                && bytes.get(i + 2).is_some_and(u8::is_ascii_hexdigit);
            if !ok {
                return Err(Reject::EnvExpansion);
            }
            i += 3;
        } else {
            i += 1;
        }
    }
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    if authority.contains('@') {
        return Err(Reject::BadUrl);
    }
    let (host, port) = split_authority(authority)?;
    check_host_or_bracketed(host)?;
    if let Some(p) = port {
        check_port(p)?;
    }
    let path = &rest[end..];
    // curl expands `[1-999]` and `{a,b}` into many requests; brackets only belong to IPv6 hosts.
    if path.contains(['[', ']']) {
        return Err(Reject::ShellMeta);
    }
    let path_only = path.split(['?', '#']).next().unwrap_or("");
    if path_only.split('/').any(|s| s == "..") {
        return Err(Reject::PathTraversal);
    }
    Ok(())
}

fn split_authority(a: &str) -> Result<(&str, Option<&str>), Reject> {
    if let Some(stripped) = a.strip_prefix('[') {
        let close = stripped.find(']').ok_or(Reject::BadUrl)?;
        let host = &a[..close + 2];
        let after = &stripped[close + 1..];
        return match after {
            "" => Ok((host, None)),
            _ => match after.strip_prefix(':') {
                Some(p) => Ok((host, Some(p))),
                None => Err(Reject::BadUrl),
            },
        };
    }
    match a.rsplit_once(':') {
        Some((h, p)) => Ok((h, Some(p))),
        None => Ok((a, None)),
    }
}

fn check_host_or_bracketed(h: &str) -> Result<(), Reject> {
    if let Some(inner) = h.strip_prefix('[').and_then(|x| x.strip_suffix(']')) {
        return inner.parse::<Ipv6Addr>().map(|_| ()).map_err(|_| Reject::BadHost);
    }
    check_host(h)
}

fn check_user(v: &str) -> Result<(), Reject> {
    check_len(v, 64)?;
    if v.starts_with('-') {
        return Err(Reject::LeadingDash);
    }
    let ok = v.matches('\\').count() <= 1
        && v.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-' | '@' | '\\'))
        && !v.starts_with('\\')
        && !v.contains("..");
    if ok {
        Ok(())
    } else {
        Err(Reject::BadName)
    }
}

fn check_name(v: &str) -> Result<(), Reject> {
    check_len(v, 128)?;
    if v.starts_with('-') {
        return Err(Reject::LeadingDash);
    }
    if v.contains("..") {
        return Err(Reject::PathTraversal);
    }
    if v.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '_' | '-')) {
        Ok(())
    } else {
        Err(Reject::BadName)
    }
}

/// Go `config.SanitizeArg`: removes `& | ; $ > < ` CR LF` and trims. Kept for text that is never
/// executed (widgets) and for parity tests; command parameters are rejected instead.
pub fn sanitize_arg(val: &str) -> String {
    val.chars()
        .filter(|c| !matches!(c, '&' | '|' | ';' | '$' | '>' | '<' | '`' | '\n' | '\r'))
        .collect::<String>()
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_desktop_arguments_keep_each_value_in_its_own_option() {
        assert_eq!(rdp_arguments("192.0.2.1", None).unwrap(), "/v:192.0.2.1");
        assert_eq!(rdp_arguments("::1", Some("DOMAIN\\user")).unwrap(), "/v:[::1] /u:DOMAIN\\user");
        assert_eq!(rdp_arguments("desktop", Some("user@example.com")).unwrap(), "/v:desktop /u:user@example.com");
        assert!(rdp_arguments("desktop extra", None).is_err());
        assert!(rdp_arguments("desktop", Some("user extra")).is_err());
    }

    #[test]
    fn model_web_addresses_use_the_strict_url_rule() {
        assert_eq!(model_browser_url("example.com").unwrap(), "https://example.com");
        assert_eq!(model_browser_url("HTTPS://example.com/a").unwrap(), "HTTPS://example.com/a");
        for value in ["https://example.com\n", "https://example.com/\t", "custom:example", "//example.com"] {
            assert!(model_browser_url(value).is_err());
        }
    }

    #[test]
    fn sanitize_matches_go() {
        assert_eq!(sanitize_arg("127.0.0.1; rm -rf /"), "127.0.0.1 rm -rf /");
        assert_eq!(sanitize_arg("127.0.0.1; whoami"), "127.0.0.1 whoami");
        assert_eq!(sanitize_arg(" a&b|c;d$e>f<g`h\ni\rj "), "abcdefghij");
    }

    #[test]
    fn hosts() {
        for ok in ["8.8.8.8", "example.com", "localhost", "a-b.example.co.uk", "::1", "2001:db8::1", "example.com."] {
            assert!(check_host(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "-n",
            "-n 5",
            "a b",
            "999.1.1.1",
            "1.2.3",
            "a..b",
            "-a.com",
            "a-.com",
            "fe80::1%eth0",
            "host:80",
            "exa$mple.com",
            "ex;ample",
            "%COMPUTERNAME%",
            "пример.укр",
            "a/b",
        ] {
            assert!(check_host(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn ports() {
        assert!(check_port("80").is_ok() && check_port("65535").is_ok());
        for bad in ["0", "65536", "-1", "80 ", "8o", "", "123456", "80;", "+80"] {
            assert!(check_port(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn urls() {
        for ok in [
            "https://example.com",
            "http://example.com:8080/a/b?x=1&y=2#f",
            "https://example.com/a%20b",
            "http://[::1]:80/",
        ] {
            assert!(check_url(ok).is_ok(), "{ok}");
        }
        for bad in [
            "ftp://example.com",
            "file:///C:/x",
            "example.com",
            "https://example.com/;calc",
            "https://example.com/|x",
            "https://user@example.com",
            "https://example.com/%PATH%",
            "https://example.com/a/../b",
            "https://example.com/a b",
            "https://-oX.example.com",
            "https://example.com:99999",
            "https://exa mple.com",
            "\\\\server\\share",
            "https://example.com/`x`",
            "https://example.com/$(x)",
            "https://example.com/[1-100000]",
            "https://example.com/{a,b}",
        ] {
            assert!(check_url(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn text_injection() {
        for bad in [
            "a; b",
            "a & b",
            "a | b",
            "$(whoami)",
            "`x`",
            "a\nb",
            "a\rb",
            "say \"hi\"",
            "it's",
            "%PATH%",
            "%COMPUTERNAME%x",
            "..\\..\\x",
            "a/../b",
            "\\\\server\\share",
            "//server/share",
            "-oProxy",
            "(a)",
            "a^b",
            "a!b",
            "a>b",
            "a<b",
            "a\0b",
        ] {
            assert!(validate_value(ParamKind::Text, bad).is_err(), "{bad:?}");
        }
        assert_eq!(validate_value(ParamKind::Text, "  hello world ").unwrap(), "hello world");
        assert_eq!(validate_value(ParamKind::Text, "Київ").unwrap(), "Київ");
        assert_eq!(validate_value(ParamKind::Text, ""), Err(Reject::Empty));
        assert_eq!(validate_value(ParamKind::Text, "   "), Err(Reject::Empty));
        let long = "a".repeat(MAX_VALUE_LEN + 1);
        assert_eq!(validate_value(ParamKind::Text, &long), Err(Reject::TooLong));
    }

    #[test]
    fn numbers_names_users() {
        assert!(validate_value(ParamKind::Number, "1.5e3").is_ok());
        assert!(validate_value(ParamKind::Number, "1; 2").is_err());
        assert!(validate_value(ParamKind::Number, "NaN").is_err());
        assert!(validate_value(ParamKind::Integer, "-12").is_ok());
        assert!(validate_value(ParamKind::Integer, "1.5").is_err());
        assert!(validate_value(ParamKind::Integer, "99999999999999999999").is_err());
        assert!(validate_value(ParamKind::Name, "frontend").is_ok());
        assert!(validate_value(ParamKind::Name, "..").is_err());
        assert!(validate_value(ParamKind::Name, "a\\b").is_err());
        assert!(validate_value(ParamKind::Name, "-rf").is_err());
        assert!(validate_value(ParamKind::UserName, "DOMAIN\\user").is_ok());
        assert!(validate_value(ParamKind::UserName, "user@corp.com").is_ok());
        assert!(validate_value(ParamKind::UserName, "\\\\srv\\u").is_err());
        assert!(validate_value(ParamKind::UserName, "a;b").is_err());
    }

    #[test]
    fn widget_text_is_lenient_but_bounded() {
        assert!(validate_value(ParamKind::WidgetText, "(145 * 12) / 4").is_ok());
        assert!(validate_value(ParamKind::WidgetText, "https://x.com/?a=1&b=2").is_ok());
        assert!(validate_value(ParamKind::WidgetText, "a\0b").is_err());
        assert!(validate_value(ParamKind::WidgetText, &"a".repeat(MAX_WIDGET_VALUE_LEN + 1)).is_err());
    }

    #[test]
    fn kind_selection() {
        assert_eq!(kind_for("target", "string", true), ParamKind::Host);
        assert_eq!(kind_for("port", "string", true), ParamKind::Port);
        assert_eq!(kind_for("url", "string", true), ParamKind::HttpUrl);
        assert_eq!(kind_for("anything", "string", true), ParamKind::Text);
        assert_eq!(kind_for("length", "integer", false), ParamKind::Integer);
        assert_eq!(kind_for("target", "string", false), ParamKind::WidgetText);
    }
}
