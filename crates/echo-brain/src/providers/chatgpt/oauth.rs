use echo_core::i18n::tr;
use serde::Deserialize;

use crate::http::{HttpClient, HttpError};
use crate::providers::error::ProviderError;

pub const DEFAULT_ISSUER: &str = "https://auth.openai.com";
pub const DEFAULT_AUTHORIZE_ENDPOINT: &str = "https://auth.openai.com/api/accounts/authorize";
pub const DEFAULT_TOKEN_ENDPOINT: &str = "https://auth.openai.com/api/accounts/oauth/token";
pub const DEFAULT_JWKS_ENDPOINT: &str = "https://auth.openai.com/.well-known/jwks.json";
pub const DEFAULT_OIDC_CONFIG_ENDPOINT: &str = "https://auth.openai.com/.well-known/openid-configuration";
pub const DEFAULT_API_BASE: &str = "https://api.openai.com/v1";
pub const DEFAULT_RESOURCE: &str = "https://api.openai.com/v1";
pub const DYNAMIC_CLIENT_ID: &str = "dynamic_agent_client";
pub const REQUIRED_SCOPE: &str = "chatgpt.tokens.use.direct";
pub const DEFAULT_SCOPES: &str = "openid profile email offline_access resource.invoke chatgpt.tokens.use.direct";
pub const AGENT_NAME_HINT: &str = "Echo Aide";

#[derive(Clone, Default)]
pub struct AuthorizeParams<'a> {
    pub authorize_endpoint: &'a str,
    pub client_id: &'a str,
    pub ext_agent_host_id: &'a str,
    pub redirect_uri: &'a str,
    pub resource: &'a str,
    pub state: &'a str,
    pub nonce: &'a str,
    pub code_challenge: &'a str,
    pub login_hint: &'a str,
    pub id_token_hint: &'a str,
    pub first_registration: bool,
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut raw = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'+' {
            raw.push(b' ');
            i += 1;
        } else if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(h), Some(l)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                raw.push((h << 4) | l);
                i += 3;
                continue;
            }
            raw.push(bytes[i]);
            i += 1;
        } else {
            raw.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&raw).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub fn parse_query(raw: &str) -> Vec<(String, String)> {
    let raw = raw.strip_prefix('?').unwrap_or(raw);
    if raw.is_empty() {
        return Vec::new();
    }
    raw.split('&')
        .filter(|part| !part.is_empty())
        .map(|part| match part.split_once('=') {
            Some((k, v)) => (percent_decode(k), percent_decode(v)),
            None => (percent_decode(part), String::new()),
        })
        .collect()
}

pub fn query_get<'a>(query: &'a [(String, String)], key: &str) -> Option<&'a str> {
    query.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
}

pub fn build_authorize_url(p: &AuthorizeParams<'_>) -> String {
    let endpoint =
        if p.authorize_endpoint.trim().is_empty() { DEFAULT_AUTHORIZE_ENDPOINT } else { p.authorize_endpoint.trim() };
    let resource = if p.resource.trim().is_empty() { DEFAULT_RESOURCE } else { p.resource.trim() };
    let mut pairs: Vec<(&str, &str)> = Vec::with_capacity(11);
    if p.first_registration || p.client_id.trim().is_empty() {
        pairs.push(("client_id", DYNAMIC_CLIENT_ID));
        pairs.push(("agent_name_hint", AGENT_NAME_HINT));
    } else {
        pairs.push(("client_id", p.client_id));
        if !p.login_hint.is_empty() {
            pairs.push(("login_hint", p.login_hint));
        }
        if !p.id_token_hint.is_empty() {
            pairs.push(("id_token_hint", p.id_token_hint));
        }
    }
    pairs.extend([
        ("ext_agent_host_id", p.ext_agent_host_id),
        ("response_type", "code"),
        ("redirect_uri", p.redirect_uri),
        ("scope", DEFAULT_SCOPES),
        ("resource", resource),
        ("state", p.state),
        ("nonce", p.nonce),
        ("code_challenge_method", "S256"),
        ("code_challenge", p.code_challenge),
    ]);
    let sep = if endpoint.contains('?') { "&" } else { "?" };
    let mut out = String::from(endpoint);
    out.push_str(sep);
    for (i, (k, v)) in pairs.iter().enumerate() {
        if i > 0 {
            out.push('&');
        }
        out.push_str(&percent_encode(k));
        out.push('=');
        out.push_str(&percent_encode(v));
    }
    out
}

#[derive(Clone, PartialEq, Eq)]
pub struct CallbackData {
    pub code: String,
    pub client_id: String,
    pub scopes: Vec<String>,
}

pub fn validate_callback(
    query: &[(String, String)],
    expected_state: &str,
    first_registration: bool,
    expected_client_id: &str,
) -> Result<CallbackData, String> {
    if expected_state.is_empty() || query_get(query, "state") != Some(expected_state) {
        return Err(tr("Invalid OAuth state parameter").into());
    }
    if let Some(err_code) = query_get(query, "error").map(str::trim).filter(|s| !s.is_empty()) {
        if err_code == "access_denied" {
            return Err(tr("Sign-in cancelled by user").into());
        }
        return Err(format!("{}: {}", tr("Authorization failed"), safe_code(err_code)));
    }
    let code = query_get(query, "code")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| tr("The server did not return an authorization code").to_string())?;
    let mut returned_client_id = query_get(query, "client_id").map(str::trim).unwrap_or("").to_string();
    if first_registration {
        if returned_client_id.is_empty() {
            return Err(tr("Registration incomplete: missing client_id").into());
        }
        if returned_client_id == DYNAMIC_CLIENT_ID {
            return Err(tr("Invalid issued client_id").into());
        }
    } else if !returned_client_id.is_empty() && returned_client_id != expected_client_id {
        return Err(tr("The server returned a different client_id").into());
    } else if returned_client_id.is_empty() {
        returned_client_id = expected_client_id.to_string();
    }
    let scopes = split_scopes(query_get(query, "scope").unwrap_or(""));
    Ok(CallbackData { code: code.to_string(), client_id: returned_client_id, scopes })
}

pub fn split_scopes(raw: &str) -> Vec<String> {
    raw.split_whitespace().map(str::to_string).collect()
}

pub fn has_scope(scopes: &[String], target: &str) -> bool {
    scopes.iter().any(|s| s == target)
}

// No `Debug`: every field is a secret.
#[derive(Deserialize)]
pub struct TokenResponse {
    #[serde(default)]
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: String,
    #[serde(default)]
    pub id_token: String,
    #[serde(default)]
    pub token_type: String,
    #[serde(default)]
    pub expires_in: i64,
    #[serde(default)]
    pub scope: String,
}

/// A failed token call, already free of server text that could hold a secret.
pub struct OAuthError {
    /// The refresh token is dead: sign in again.
    pub terminal: bool,
    pub error: ProviderError,
}

/// An OAuth error code as it may be shown: short and plain.
pub fn safe_code(code: &str) -> String {
    code.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_').take(64).collect()
}

pub fn is_terminal_refresh_code(code: &str) -> bool {
    matches!(
        code.trim().to_lowercase().as_str(),
        "invalid_grant"
            | "invalid_refresh_token"
            | "token_expired"
            | "refresh_token_expired"
            | "refresh_token_invalidated"
            | "refresh_token_reused"
    )
}

fn status_error(status: u16, body: &str, retry_after: Option<u64>) -> OAuthError {
    let code = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v["error"].as_str().map(safe_code))
        .unwrap_or_default();
    let message = format!("OAuth error (HTTP {status}) {code}");
    OAuthError {
        terminal: is_terminal_refresh_code(&code),
        error: ProviderError::from_status(status, message.trim_end(), retry_after),
    }
}

fn post_token_form(client: &HttpClient, endpoint: &str, fields: &[(&str, &str)]) -> Result<TokenResponse, OAuthError> {
    let unreadable = || ProviderError::Protocol(tr("Unreadable answer from the sign-in server").into());
    let resp: TokenResponse =
        client.post_form(endpoint, &[("Accept", "application/json")], fields).map_err(|e| match e {
            HttpError::Status { status, body, retry_after } => status_error(status, &body, retry_after),
            // A JSON parse error may quote the answer, which holds the tokens.
            HttpError::Protocol(_) => OAuthError { terminal: false, error: unreadable() },
            other => OAuthError { terminal: false, error: ProviderError::from_http(&other) },
        })?;
    if resp.access_token.is_empty() {
        return Err(OAuthError { terminal: false, error: unreadable() });
    }
    Ok(resp)
}

pub fn exchange_code(
    client: &HttpClient,
    token_endpoint: &str,
    client_id: &str,
    code: &str,
    verifier: &str,
    redirect_uri: &str,
    resource: &str,
) -> Result<TokenResponse, OAuthError> {
    let res = if resource.trim().is_empty() { DEFAULT_RESOURCE } else { resource.trim() };
    let fields = [
        ("grant_type", "authorization_code"),
        ("client_id", client_id),
        ("code", code),
        ("code_verifier", verifier),
        ("redirect_uri", redirect_uri),
        ("resource", res),
    ];
    post_token_form(client, token_endpoint, &fields)
}

pub fn refresh_token_call(
    client: &HttpClient,
    token_endpoint: &str,
    client_id: &str,
    refresh_tok: &str,
    resource: &str,
) -> Result<TokenResponse, OAuthError> {
    let res = if resource.trim().is_empty() { DEFAULT_RESOURCE } else { resource.trim() };
    let fields =
        [("grant_type", "refresh_token"), ("client_id", client_id), ("refresh_token", refresh_tok), ("resource", res)];
    post_token_form(client, token_endpoint, &fields)
}

/// Best effort: the local sign-out has already happened.
pub fn revoke_token(client: &HttpClient, oidc_config_endpoint: &str, client_id: &str, refresh_tok: &str) {
    #[derive(Deserialize)]
    struct OidcCfg {
        #[serde(default)]
        revocation_endpoint: String,
    }
    let Ok(cfg) = client.get_json::<OidcCfg>(oidc_config_endpoint, &[("Accept", "application/json")]) else {
        return;
    };
    let endpoint = cfg.revocation_endpoint.trim();
    // The token never leaves over plain HTTP, except to a loopback test server.
    let local = oidc_config_endpoint.starts_with("http://127.0.0.1:") && endpoint.starts_with("http://127.0.0.1:");
    if !endpoint.starts_with("https://") && !local {
        return;
    }
    let fields = [("token", refresh_tok), ("token_type_hint", "refresh_token"), ("client_id", client_id)];
    if client.post_form_empty(endpoint, &[], &fields).is_err() {
        echo_platform::warn!("ChatGPT token revocation failed");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn build_authorize_url_cases() {
        let first = build_authorize_url(&AuthorizeParams {
            ext_agent_host_id: "urn:uuid:host-1",
            redirect_uri: "http://127.0.0.1:1455/auth/callback",
            state: "st-1",
            nonce: "nc-1",
            code_challenge: "ch-1",
            first_registration: true,
            ..Default::default()
        });
        let q1 = parse_query(first.split_once('?').unwrap().1);
        assert_eq!(query_get(&q1, "client_id"), Some(DYNAMIC_CLIENT_ID));
        assert!(first.contains("agent_name_hint=Echo%20Aide"));
        assert!(query_get(&q1, "redirect_uri").is_some_and(|v| v.contains(":1455/")));
        assert_eq!(query_get(&q1, "scope"), Some(DEFAULT_SCOPES));
        assert_eq!(query_get(&q1, "resource"), Some(DEFAULT_RESOURCE));

        let repeat = build_authorize_url(&AuthorizeParams {
            client_id: "oaiapp_saved",
            ext_agent_host_id: "urn:uuid:host-1",
            redirect_uri: "http://127.0.0.1:1455/auth/callback",
            state: "st-2",
            nonce: "nc-2",
            code_challenge: "ch-2",
            login_hint: "user@example.com",
            id_token_hint: "id-tok",
            first_registration: false,
            ..Default::default()
        });
        let q2 = parse_query(repeat.split_once('?').unwrap().1);
        assert_eq!(query_get(&q2, "client_id"), Some("oaiapp_saved"));
        assert_eq!(query_get(&q2, "agent_name_hint"), None);
        assert_eq!(query_get(&q2, "login_hint"), Some("user@example.com"));
        assert_eq!(query_get(&q2, "id_token_hint"), Some("id-tok"));
    }

    #[test]
    fn validate_callback_cases() {
        let q = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
            pairs.iter().map(|(k, v)| ((*k).into(), (*v).into())).collect()
        };
        assert!(validate_callback(
            &q(&[("state", "wrong"), ("code", "c"), ("client_id", "oai")]),
            "expected",
            true,
            ""
        )
        .is_err());
        assert!(validate_callback(&q(&[("state", "ok"), ("error", "access_denied")]), "ok", true, "").is_err());
        assert!(validate_callback(&q(&[("state", "ok"), ("code", "c")]), "ok", true, "").is_err());
        assert!(validate_callback(
            &q(&[("state", "ok"), ("code", "c"), ("client_id", DYNAMIC_CLIENT_ID)]),
            "ok",
            true,
            ""
        )
        .is_err());
        assert!(validate_callback(&q(&[("state", "ok"), ("code", "c"), ("client_id", "other")]), "ok", false, "oai_1")
            .is_err());
        let ok = validate_callback(&q(&[("state", "ok"), ("code", "c")]), "ok", false, "oai_1").unwrap();
        assert_eq!(ok.client_id, "oai_1");
    }
}
