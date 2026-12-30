use std::sync::Mutex;

use echo_core::i18n::tr;
use serde::Deserialize;
use serde_json::Value;

use echo_core::update::sha256::hash_bytes;
use echo_platform::signature::{verify_es256, verify_rs256};

use super::pkce::base64url_decode;
use crate::http::HttpClient;

const CLOCK_SKEW_SECS: i64 = 60;
const JWKS_TTL_SECS: i64 = 3600;

#[derive(Clone, Debug, Deserialize)]
pub struct JwkKey {
    #[serde(default)]
    pub kty: String,
    #[serde(default)]
    pub kid: String,
    #[serde(default)]
    pub crv: String,
    #[serde(default)]
    pub n: String,
    #[serde(default)]
    pub e: String,
    #[serde(default)]
    pub x: String,
    #[serde(default)]
    pub y: String,
}

#[derive(Default)]
pub struct JwksCache {
    inner: Mutex<JwksState>,
}

#[derive(Default)]
struct JwksState {
    keys: Vec<JwkKey>,
    fetched_at: i64,
}

impl JwksCache {
    fn get_keys(&self, client: &HttpClient, endpoint: &str, force: bool, now: i64) -> Result<Vec<JwkKey>, String> {
        let mut guard = self.inner.lock().map_err(|_| "JWKS lock poisoned".to_string())?;
        if !force && !guard.keys.is_empty() && now - guard.fetched_at < JWKS_TTL_SECS {
            return Ok(guard.keys.clone());
        }
        #[derive(Deserialize)]
        struct Doc {
            #[serde(default)]
            keys: Vec<JwkKey>,
        }
        let doc: Doc = client
            .get_json(endpoint, &[("Accept", "application/json")])
            .map_err(|_| tr("Could not load the ID token signing keys").to_string())?;
        guard.keys = doc.keys.clone();
        guard.fetched_at = now;
        Ok(doc.keys)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IdTokenClaims {
    pub sub: String,
    pub email: String,
}

#[derive(Deserialize)]
struct JwtHeader {
    #[serde(default)]
    alg: String,
    #[serde(default)]
    kid: String,
}

#[derive(Deserialize)]
struct JwtPayload {
    #[serde(default)]
    iss: String,
    #[serde(default)]
    sub: String,
    #[serde(default)]
    aud: Value,
    #[serde(default)]
    exp: i64,
    #[serde(default)]
    nonce: String,
    #[serde(default)]
    email: String,
}

fn parse_audience(raw: &Value) -> Vec<String> {
    if let Some(single) = raw.as_str().filter(|s| !s.is_empty()) {
        return vec![single.to_string()];
    }
    if let Some(arr) = raw.as_array() {
        return arr.iter().filter_map(|v| v.as_str()).map(str::to_string).collect();
    }
    Vec::new()
}

fn find_jwk(
    client: &HttpClient,
    cache: &JwksCache,
    endpoint: &str,
    alg: &str,
    kid: &str,
    now: i64,
) -> Result<JwkKey, String> {
    let want_kty = if alg == "ES256" { "EC" } else { "RSA" };
    for attempt in 0..2 {
        let keys = cache.get_keys(client, endpoint, attempt == 1, now)?;
        let mut matches = Vec::new();
        for k in keys {
            if k.kty != want_kty {
                continue;
            }
            if !kid.is_empty() {
                if k.kid == kid {
                    return Ok(k);
                }
                continue;
            }
            matches.push(k);
        }
        if kid.is_empty() && matches.len() == 1 {
            return Ok(matches.remove(0));
        }
    }
    Err(tr("ID token signing key not found").into())
}

fn verify_jwt_signature(alg: &str, k: &JwkKey, digest: &[u8; 32], sig: &[u8]) -> Result<(), String> {
    let part = |value: &str| base64url_decode(value).ok_or_else(|| tr("Invalid ID token signing key").to_string());
    let valid = match alg {
        "RS256" => verify_rs256(&part(&k.n)?, &part(&k.e)?, digest, sig),
        "ES256" if k.crv == "P-256" => verify_es256(&part(&k.x)?, &part(&k.y)?, digest, sig),
        _ => false,
    };
    if valid {
        Ok(())
    } else {
        Err(tr("Invalid ID token signature").into())
    }
}

/// What the token of this sign-in must say.
pub struct Expected<'a> {
    pub issuer: &'a str,
    pub client_id: &'a str,
    pub nonce: &'a str,
    pub now: i64,
}

pub fn verify_id_token(
    client: &HttpClient,
    cache: &JwksCache,
    jwks_endpoint: &str,
    raw_jwt: &str,
    expected: &Expected<'_>,
) -> Result<IdTokenClaims, String> {
    let mut parts = raw_jwt.split('.');
    let (Some(h_part), Some(p_part), Some(s_part), None) = (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(tr("Invalid ID token format").into());
    };
    if h_part.is_empty() || p_part.is_empty() || s_part.is_empty() {
        return Err(tr("Invalid ID token format").into());
    }

    let hdr_bytes = base64url_decode(h_part).ok_or_else(|| tr("Invalid ID token header").to_string())?;
    let header: JwtHeader =
        serde_json::from_slice(&hdr_bytes).map_err(|_| tr("Invalid ID token header JSON").to_string())?;
    if header.alg != "RS256" && header.alg != "ES256" {
        return Err(tr("Unsupported ID token algorithm").into());
    }

    let payload_bytes = base64url_decode(p_part).ok_or_else(|| tr("Invalid ID token payload").to_string())?;
    let payload: JwtPayload =
        serde_json::from_slice(&payload_bytes).map_err(|_| tr("Invalid ID token payload JSON").to_string())?;

    if payload.iss != expected.issuer {
        return Err(tr("Invalid issuer in ID token").into());
    }
    let aud_list = parse_audience(&payload.aud);
    if !aud_list.iter().any(|a| a == expected.client_id) {
        return Err(tr("Invalid audience in ID token").into());
    }
    if payload.exp <= 0 || expected.now > payload.exp + CLOCK_SKEW_SECS {
        return Err(tr("ID token has expired").into());
    }
    if expected.nonce.is_empty() || payload.nonce != expected.nonce {
        return Err(tr("Invalid nonce in ID token").into());
    }
    if payload.sub.trim().is_empty() {
        return Err(tr("Missing sub in ID token").into());
    }

    let sig = base64url_decode(s_part).ok_or_else(|| tr("Invalid ID token signature").to_string())?;
    let signing_input = format!("{h_part}.{p_part}");
    let digest = hash_bytes(signing_input.as_bytes());
    let key = find_jwk(client, cache, jwks_endpoint, &header.alg, &header.kid, expected.now)?;
    verify_jwt_signature(&header.alg, &key, &digest, &sig)?;

    Ok(IdTokenClaims { sub: payload.sub, email: payload.email })
}
